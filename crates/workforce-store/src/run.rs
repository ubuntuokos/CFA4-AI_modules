// SPDX-License-Identifier: GPL-3.0-or-later
//! The run and step rows, and the one transaction that moves a run forward.

use std::collections::{BTreeMap, BTreeSet};

use cfa4_store::tasks::TaskStore;
use cfa4_store::{Store, StoreError, ext};
use cfa4_tasks::{Denied, Estimate, MissedStart, NewTask, QueueConfig, QueueError, Request, StartMode, State, UtcMs};
use cfa4_workforce::{
    CompletionEvent, DelegationClass, DirectorBlocker, DirectorPlanBundle, DirectorPorts, DirectorRunState, FailureClass, FailurePolicy, FrozenWorkPlan, Hold,
    HumanDecision, HumanDecisionKind, HumanGateRequest, MAX_SUBWORKFLOW_DEPTH, NodeType, OperationType, OrchestrationDirector, RUN_STATE_SCHEMA,
    RetryAllowance, RetryRequest, RoutingOutcome, RunProfile, RunStateDocument, StepBinding, Subtask, SubtaskState, WorkPlan, WorkPlanState, WorkforceError,
    admit_retry, digest_of, retry_delay_ms, retry_rule, satisfy_human_gate, sha256_hex,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::Transaction;

use crate::ports::{Collect, Delegated, Gates, StepPlanner, Work};
use crate::profile::{changes_result, check, next_request, requested, start_mode};
use crate::{MAX_ATTEMPTS, OutputRef, OutputVerifier, RunError, SCHEMA_ID, SUBJECT_PREFIX};

const MAX_ASSET_CHARS: usize = 4096;
/// A step row whose `task_id` names a child run.
const CHILD_PREFIX: &str = "sub-";
const MAX_CODE_CHARS: usize = 128;
const MAX_DETAIL_BYTES: usize = 4096;
/// Most open runs one [`WorkforceStore::open_runs`] call returns.
const MAX_OPEN_RUNS: i64 = 1000;

/// A run to create.
pub struct NewRun<'a> {
    /// Client-generated UUID; creating the same run again does nothing.
    pub run_id: &'a str,
    pub bundle: &'a DirectorPlanBundle,
    pub profile: &'a RunProfile,
    pub project_id: &'a str,
    pub created_by: &'a str,
    pub correlation_id: &'a str,
}

/// What one advance did.
#[derive(Debug)]
pub struct RunReport {
    pub state: WorkPlanState,
    /// Tasks submitted by this call.
    pub submitted: Vec<String>,
    /// Gates that became pending: a person has to decide.
    pub gates: Vec<HumanGateRequest>,
    /// Steps whose earlier result no longer counts.
    pub invalidated: Vec<String>,
    pub blockers: Vec<DirectorBlocker>,
    pub blocked: Vec<ResourceBlock>,
}

/// One attempt of one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepRecord {
    pub step_id: String,
    pub attempt: u32,
    pub task_id: String,
    pub state: String,
    pub step_digest: String,
    pub input_digest: String,
    pub output: Option<OutputRef>,
    pub superseded_by: Option<u32>,
    pub failure_class: Option<FailureClass>,
    /// Parameters a person set for this step; the executor applies them over the frozen inputs.
    pub override_params: Option<Value>,
    /// What was asked for (`requested`, `variant`, `precision`) and what happened at recovery. The
    /// reservation that was granted is on the task.
    pub recovery: Option<Value>,
}

/// A step whose task cannot run on this machine as asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceBlock {
    pub step_id: String,
    pub task_id: String,
    pub denied: Denied,
    /// A fallback exists that changes the result: [`WorkforceStore::approve_fallback`].
    pub fallback_needs_approval: bool,
}

/// What one step of a run would ask for, shown before it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepForecast {
    pub step_id: String,
    pub request: Request,
    pub start: StartMode,
    pub estimate: Option<Estimate>,
}

/// The requests and estimated durations of the steps of a run that is not created yet.
pub fn forecast(bundle: &DirectorPlanBundle, profile: &RunProfile, planner: &dyn StepPlanner) -> Vec<StepForecast> {
    let Some(frozen) = bundle.frozen.as_ref() else { return Vec::new() };
    frozen
        .plan()
        .subtasks
        .iter()
        .filter(|s| s.node_type == NodeType::Action)
        .filter_map(|step| {
            let own = profile.steps.get(&step.id);
            let task = requested(planner.plan(step)?, own).ok()?;
            Some(StepForecast { step_id: step.id.clone(), request: task.request, start: start_mode(own, None), estimate: planner.estimate(step) })
        })
        .collect()
}

/// The parts of a [`DirectorPlanBundle`] that the WorkPlan does not hold.
#[derive(Serialize, Deserialize)]
struct StoredBundle {
    classification: DelegationClass,
    bindings: Vec<StepBinding>,
    blockers: Vec<DirectorBlocker>,
}

struct Loaded {
    bundle: DirectorPlanBundle,
    run: DirectorRunState,
    profile: RunProfile,
    project_id: String,
    hold: Option<Hold>,
    depth: u16,
    created_by: String,
}

/// What makes a step run again.
#[derive(Clone, Copy)]
enum Change<'a> {
    None,
    Params(&'a Value, &'a HumanDecision),
    Fallback(&'a HumanDecision),
}

/// Durable WorkPlan runs of a store.
pub struct WorkforceStore {
    store: Store,
    tasks: TaskStore,
    director: OrchestrationDirector,
}

impl WorkforceStore {
    pub fn new(store: Store, queue: QueueConfig) -> Self {
        let tasks = store.tasks(queue);
        Self { store, tasks, director: OrchestrationDirector::new() }
    }

    /// Persist a planned run in `READY`; nothing is submitted until [`WorkforceStore::advance`].
    pub async fn create_run(&self, new: &NewRun<'_>) -> Result<(), RunError> {
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        self.insert_run(&tx, new, None).await?;
        tx.commit().await.map_err(ext::postgres_error)?;
        Ok(())
    }

    async fn insert_run(&self, tx: &Transaction<'_>, new: &NewRun<'_>, parent: Option<Parent<'_>>) -> Result<(), RunError> {
        ext::check_uuid("run_id", new.run_id)?;
        ext::check_text("project_id", new.project_id, 1, 256)?;
        ext::check_text("created_by", new.created_by, 1, 256)?;
        let frozen = new.bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        let plan = frozen.plan();
        new.profile.validate_against(plan)?;
        for step in new.profile.steps.values() {
            check(step).map_err(|_| WorkforceError::Field("profile.id"))?;
        }
        let run = self.director.start_run(new.bundle, new.correlation_id)?;
        let stored =
            StoredBundle { classification: new.bundle.classification.clone(), bindings: new.bundle.bindings.clone(), blockers: new.bundle.blockers.clone() };
        let profile_digest = new.profile.digest()?;
        let (state, wait_reason) = state_columns(&run.instance.state)?;
        let (parent_run, parent_step, depth) = match parent {
            Some(p) => (Some(p.run_id), Some(p.step_id), i16::try_from(p.depth).unwrap_or(i16::MAX)),
            None => (None, None, 0),
        };
        let inserted = tx
            .execute(
                "INSERT INTO tasks.workplan_run (run_id, workplan_id, workplan_version, graph_digest, capability_digest, policy_digest, plan, bindings, \
                 profile, profile_digest, state_schema, state, wait_reason, state_doc, project_uuid, created_by, version, parent_run_id, parent_step_id, depth) \
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, 0, $17::text::uuid, $18, $19) \
                 ON CONFLICT (run_id) DO NOTHING",
                &[
                    &new.run_id,
                    &plan.workplan_id,
                    &i64::from(plan.workplan_version),
                    &frozen.graph_digest(),
                    &frozen.capability_digest(),
                    &frozen.policy_digest(),
                    &to_json(plan)?,
                    &to_json(&stored)?,
                    &to_json(new.profile)?,
                    &profile_digest,
                    &i32::try_from(cfa4_workforce::RUN_STATE_SCHEMA).unwrap_or(i32::MAX),
                    &state,
                    &wait_reason,
                    &state_doc(&run)?,
                    &new.project_id,
                    &new.created_by,
                    &parent_run,
                    &parent_step,
                    &depth,
                ],
            )
            .await
            .map_err(ext::postgres_error)?;
        if inserted == 0 {
            let row = tx
                .query_one("SELECT graph_digest, profile_digest FROM tasks.workplan_run WHERE run_id = $1::text::uuid", &[&new.run_id])
                .await
                .map_err(ext::postgres_error)?;
            let graph: String = row.try_get(0).map_err(ext::query_error)?;
            let profile: String = row.try_get(1).map_err(ext::query_error)?;
            return if graph == frozen.graph_digest() && profile == profile_digest { Ok(()) } else { Err(RunError::Conflict(new.run_id.to_owned())) };
        }
        emit_state(tx, new.run_id, &run.instance.state).await?;
        Ok(())
    }

    /// A new run of the same frozen plan and profile: every step runs again.
    pub async fn restart(&self, run_id: &str, new_run_id: &str, created_by: &str, correlation_id: &str) -> Result<(), RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        let old = load(&tx, run_id).await?;
        drop(tx);
        drop(client);
        self.create_run(&NewRun { run_id: new_run_id, bundle: &old.bundle, profile: &old.profile, project_id: &old.project_id, created_by, correlation_id })
            .await
    }

    /// The choice of a person for a run in `RECOVERY_REQUIRED` (plan 5.3): a new run of the same
    /// frozen plan and profile that keeps every result that is still intact and whose upstream
    /// results are kept too. The old run is not changed. Returns the reused steps.
    pub async fn restart_reusing(
        &self,
        run_id: &str,
        new_run_id: &str,
        verifier: &dyn OutputVerifier,
        created_by: &str,
        correlation_id: &str,
    ) -> Result<Vec<String>, RunError> {
        ext::check_uuid("run_id", run_id)?;
        ext::check_uuid("run_id", new_run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        let (bundle, profile, project_id) = load_definition(&tx, run_id).await?;
        let exists = tx.query_opt("SELECT 1 FROM tasks.workplan_run WHERE run_id = $1::text::uuid", &[&new_run_id]).await.map_err(ext::postgres_error)?;
        if exists.is_some() {
            return Err(RunError::Conflict(new_run_id.to_owned()));
        }
        let new = NewRun { run_id: new_run_id, bundle: &bundle, profile: &profile, project_id: &project_id, created_by, correlation_id };
        self.insert_run(&tx, &new, None).await?;

        let frozen = bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        let plan = frozen.plan();
        let old: Vec<StepRecord> = step_rows(&tx, run_id)
            .await?
            .into_iter()
            .filter(|r| r.superseded_by.is_none() && r.state == "SUCCEEDED" && r.output.as_ref().is_some_and(|o| verifier.matches(o)))
            .collect();
        let mut run = self.director.start_run(&bundle, correlation_id)?;
        let mut reused: BTreeSet<String> = BTreeSet::new();
        // a step is kept only after everything it depends on was kept
        loop {
            let next =
                old.iter().find(|r| !reused.contains(&r.step_id) && find(plan, &r.step_id).is_ok_and(|s| s.depends_on.iter().all(|d| reused.contains(d))));
            let Some(row) = next else { break };
            let digest = sha256_hex(format!("{}\n{new_run_id}", row.task_id).as_bytes());
            let task_id = format!("reuse-{}", digest.get(..32).unwrap_or(&digest));
            tx.execute(
                "INSERT INTO tasks.workplan_step (run_id, step_id, attempt, step_digest, input_digest, idempotency_key, task_id, state, output_ref, \
                 \"override\", recovery, finished_at) \
                 SELECT $2::text::uuid, step_id, 1, step_digest, input_digest, idempotency_key, $3, state, output_ref, \"override\", $4, now() \
                 FROM tasks.workplan_step WHERE task_id = $1",
                &[&row.task_id, &new_run_id, &task_id, &json!({ "reusedFrom": run_id })],
            )
            .await
            .map_err(ext::postgres_error)?;
            run.subtasks.insert(row.step_id.clone(), SubtaskState::Succeeded);
            if let Some(key) = &find(plan, &row.step_id)?.idempotency_key {
                run.dispatched_keys.insert(key.clone());
            }
            reused.insert(row.step_id.clone());
        }
        let before = run.instance.state.clone();
        save(&tx, new_run_id, &run, &before).await?;
        tx.commit().await.map_err(ext::postgres_error)?;
        Ok(reused.into_iter().collect())
    }

    /// Stop an unreadable run or one with a state schema this build does not know.
    async fn abandon(&self, run_id: &str, now: UtcMs) -> Result<RunReport, RunError> {
        let tasks = self.active_tasks(run_id).await?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        // only the columns: the stored state stays as evidence
        tx.execute(
            "UPDATE tasks.workplan_run SET state = 'CANCELLED', wait_reason = NULL, hold = 'stop', version = version + 1, updated_at = now() \
             WHERE run_id = $1::text::uuid AND state NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED')",
            &[&run_id],
        )
        .await
        .map_err(ext::postgres_error)?;
        emit_state(&tx, run_id, &WorkPlanState::Cancelled).await?;
        tx.commit().await.map_err(ext::postgres_error)?;
        for task_id in tasks {
            if let Err(error) = self.cancel_task(&task_id, now).await {
                log::warn!("could not cancel task {task_id}: {error}");
            }
        }
        Ok(empty_report(WorkPlanState::Cancelled))
    }

    /// An unknown state schema: nothing is migrated on its own (plan 5.3).
    async fn require_recovery(&self, tx: &Transaction<'_>, run_id: &str) -> Result<RunReport, RunError> {
        let changed = tx
            .execute(
                "UPDATE tasks.workplan_run SET state = 'RECOVERY_REQUIRED', wait_reason = NULL, version = version + 1, updated_at = now() \
                 WHERE run_id = $1::text::uuid AND state NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED', 'RECOVERY_REQUIRED')",
                &[&run_id],
            )
            .await
            .map_err(ext::postgres_error)?;
        if changed == 1 {
            emit_state(tx, run_id, &WorkPlanState::RecoveryRequired).await?;
        }
        Ok(empty_report(WorkPlanState::RecoveryRequired))
    }

    /// Child runs below `run_id` that have not ended, parents before their children.
    async fn descendants(&self, run_id: &str) -> Result<Vec<String>, RunError> {
        let client = ext::client(&self.store).await?;
        let rows = client
            .query(
                "WITH RECURSIVE tree AS ( \
                     SELECT run_id, depth, state FROM tasks.workplan_run WHERE parent_run_id = $1::text::uuid \
                     UNION ALL SELECT r.run_id, r.depth, r.state FROM tasks.workplan_run r JOIN tree t ON r.parent_run_id = t.run_id WHERE r.depth <= $2 \
                 ) SELECT run_id::text FROM tree WHERE state NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED') ORDER BY depth LIMIT $3",
                &[&run_id, &i16::try_from(MAX_SUBWORKFLOW_DEPTH).unwrap_or(i16::MAX), &MAX_OPEN_RUNS],
            )
            .await
            .map_err(ext::postgres_error)?;
        rows.iter().map(|r| r.try_get(0).map_err(|e| ext::query_error(e).into())).collect()
    }

    /// Runs that are not finished, oldest first: what to resume after a start.
    pub async fn open_runs(&self) -> Result<Vec<String>, RunError> {
        let client = ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT run_id::text FROM tasks.workplan_run WHERE state NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED') ORDER BY created_at LIMIT $1",
                &[&MAX_OPEN_RUNS],
            )
            .await
            .map_err(ext::postgres_error)?;
        rows.iter().map(|r| r.try_get(0).map_err(|e| ext::query_error(e).into())).collect()
    }

    /// The stored state of a run.
    pub async fn run_state(&self, run_id: &str) -> Result<DirectorRunState, RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        Ok(load(&tx, run_id).await?.run)
    }

    /// Every attempt of every step, superseded ones included.
    pub async fn steps(&self, run_id: &str) -> Result<Vec<StepRecord>, RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        step_rows(&tx, run_id).await
    }

    /// Record the result of a running attempt; the executor calls this before its task succeeds.
    /// Recording the same result again does nothing, another one is refused.
    pub async fn record_output(&self, run_id: &str, step_id: &str, attempt: u32, output: &OutputRef) -> Result<(), RunError> {
        ext::check_uuid("run_id", run_id)?;
        ext::check_text("step_id", step_id, 1, 256)?;
        ext::check_text("asset", &output.asset, 1, MAX_ASSET_CHARS)?;
        ext::check_sha256("sha256", &output.sha256)?;
        let attempt_column = i32::try_from(attempt).unwrap_or(i32::MAX);
        let client = ext::client(&self.store).await?;
        let updated = client
            .execute(
                "UPDATE tasks.workplan_step SET output_ref = $4 WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3 \
                 AND superseded_by IS NULL AND state = 'WAITING' AND (output_ref IS NULL OR output_ref = $4)",
                &[&run_id, &step_id, &attempt_column, &to_json(output)?],
            )
            .await
            .map_err(ext::postgres_error)?;
        if updated == 1 {
            Ok(())
        } else {
            Err(RunError::OutputRefused { step: step_id.to_owned(), attempt, reason: "not the running attempt, or it already has another result" })
        }
    }

    /// Record why the running attempt failed; the executor calls this before its task fails.
    /// Without it the failure counts as `internal` and is not retried. `detail` must hold no
    /// secret and no content.
    pub async fn record_failure(&self, run_id: &str, step_id: &str, attempt: u32, class: FailureClass, code: &str, detail: &str) -> Result<(), RunError> {
        ext::check_uuid("run_id", run_id)?;
        ext::check_text("step_id", step_id, 1, 256)?;
        ext::check_text("code", code, 1, MAX_CODE_CHARS)?;
        if detail.len() > MAX_DETAIL_BYTES || detail.contains('\0') {
            return Err(WorkforceError::Limit("failure.detail").into());
        }
        let attempt_column = i32::try_from(attempt).unwrap_or(i32::MAX);
        let client = ext::client(&self.store).await?;
        let updated = client
            .execute(
                "UPDATE tasks.workplan_step SET failure_class = $4, failure_code = $5, failure_detail = $6 \
                 WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3 AND superseded_by IS NULL AND state = 'WAITING'",
                &[&run_id, &step_id, &attempt_column, &class_name(class)?, &code, &detail],
            )
            .await
            .map_err(ext::postgres_error)?;
        if updated == 1 { Ok(()) } else { Err(RunError::Refused("not the running attempt")) }
    }

    /// Stop the run: no new step, active tasks are cancelled, finished results stay. It reaches
    /// `CANCELLED` in the [`WorkforceStore::advance`] that finds no task active any more.
    pub async fn cancel(&self, run_id: &str, planner: &dyn StepPlanner, verifier: &dyn OutputVerifier, now: UtcMs) -> Result<RunReport, RunError> {
        let client = ext::client(&self.store).await?;
        ext::check_uuid("run_id", run_id)?;
        if !readable_schema_of(&client, run_id).await? {
            return self.abandon(run_id, now).await;
        }
        drop(client);
        // children first, so that the parent finds them ended
        for child in self.descendants(run_id).await?.into_iter().rev() {
            self.set_hold(&child, Some(Hold::Stop)).await?;
            self.advance(&child, planner, verifier, now).await?;
            self.advance(&child, planner, verifier, now).await?;
        }
        self.set_hold(run_id, Some(Hold::Stop)).await?;
        self.advance(run_id, planner, verifier, now).await?;
        self.advance(run_id, planner, verifier, now).await
    }

    /// Pause the run: no new step, waiting tasks are paused. Returns the tasks that are running
    /// and will finish.
    pub async fn pause(&self, run_id: &str, now: UtcMs) -> Result<Vec<String>, RunError> {
        self.set_hold(run_id, Some(Hold::Pause)).await?;
        let mut tasks = self.active_tasks(run_id).await?;
        for child in self.descendants(run_id).await? {
            self.set_hold(&child, Some(Hold::Pause)).await?;
            tasks.extend(self.active_tasks(&child).await?);
        }
        let mut running = Vec::new();
        for task_id in tasks {
            let Some(task) = self.tasks.get(&task_id).await? else { continue };
            if matches!(task.state, State::Queued | State::Waiting) {
                self.tasks.pause(&task_id, task.version, now).await?;
            } else if !task.state.is_terminal() && task.state != State::Paused {
                running.push(task_id);
            }
        }
        Ok(running)
    }

    /// Lift a pause; the next [`WorkforceStore::advance`] dispatches again.
    pub async fn unpause(&self, run_id: &str, now: UtcMs) -> Result<(), RunError> {
        self.set_hold(run_id, None).await?;
        let mut tasks = self.active_tasks(run_id).await?;
        for child in self.descendants(run_id).await? {
            self.set_hold(&child, None).await?;
            tasks.extend(self.active_tasks(&child).await?);
        }
        for task_id in tasks {
            let Some(task) = self.tasks.get(&task_id).await? else { continue };
            if task.state == State::Paused {
                self.tasks.resume(&task_id, task.version, now).await?;
            }
        }
        Ok(())
    }

    /// A person's decision on a step that waits for approval. Only a human actor is accepted
    /// (R5.12); the caller is the GUI's own gesture path.
    pub async fn resolve_gate(&self, run_id: &str, step_id: &str, decision: &HumanDecision) -> Result<(), RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        let Loaded { bundle, run, hold, .. } = load(&tx, run_id).await?;
        if hold == Some(Hold::Stop) {
            return Err(RunError::Refused("the run is being cancelled"));
        }
        let before = run.instance.state.clone();
        let run = self.director.apply_gate_decision(run, &bundle, step_id, decision)?;
        save(&tx, run_id, &run, &before).await?;
        emit_decision(&tx, run_id, step_id, "gate", decision).await?;
        tx.commit().await.map_err(ext::postgres_error)?;
        Ok(())
    }

    /// Run `step_id` and everything that depends on it again; other branches keep their results.
    /// A step that may have had an effect outside CFA4 runs again only with
    /// `confirmed_side_effects`, which a person gives. Returns the invalidated steps.
    pub async fn rerun(
        &self,
        run_id: &str,
        step_id: &str,
        planner: &dyn StepPlanner,
        confirmed_side_effects: bool,
        now: UtcMs,
    ) -> Result<Vec<String>, RunError> {
        self.invalidate(run_id, step_id, planner, confirmed_side_effects, Change::None, now).await
    }

    /// A person allows the fallback profile of `step_id` although it changes the result; the step
    /// and its dependents run again with it. Only a human actor is accepted (R5.12).
    pub async fn approve_fallback(
        &self,
        run_id: &str,
        step_id: &str,
        planner: &dyn StepPlanner,
        decision: &HumanDecision,
        confirmed_side_effects: bool,
        now: UtcMs,
    ) -> Result<Vec<String>, RunError> {
        if satisfy_human_gate(decision)? != HumanDecisionKind::Approved {
            return Err(RunError::Refused("the fallback was not approved"));
        }
        self.invalidate(run_id, step_id, planner, confirmed_side_effects, Change::Fallback(decision), now).await
    }

    /// Change the parameters of a step that has run or is running, then run it and its dependents
    /// again. The frozen plan does not change; earlier approvals of those steps lapse.
    pub async fn override_step(
        &self,
        run_id: &str,
        step_id: &str,
        params: &Value,
        planner: &dyn StepPlanner,
        decision: &HumanDecision,
        now: UtcMs,
    ) -> Result<Vec<String>, RunError> {
        if satisfy_human_gate(decision)? != HumanDecisionKind::Approved {
            return Err(RunError::Refused("the change was not approved"));
        }
        if !params.is_object() || serde_json::to_vec(params).map_err(|e| WorkforceError::Parse(e.to_string()))?.len() > MAX_DETAIL_BYTES {
            return Err(WorkforceError::Field("override").into());
        }
        self.invalidate(run_id, step_id, planner, true, Change::Params(params, decision), now).await
    }

    async fn invalidate(
        &self,
        run_id: &str,
        step_id: &str,
        planner: &dyn StepPlanner,
        confirmed_side_effects: bool,
        change: Change<'_>,
        now: UtcMs,
    ) -> Result<Vec<String>, RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        let Loaded { bundle, mut run, hold, profile, .. } = load(&tx, run_id).await?;
        if hold == Some(Hold::Stop) {
            return Err(RunError::Refused("the run is cancelled"));
        }
        let before = run.instance.state.clone();
        let frozen = bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        let plan = frozen.plan();
        find(plan, step_id)?;
        let mut affected = with_dependents(plan, BTreeSet::from([step_id.to_owned()]));
        // the reserve of an invalidated step is invalid with it
        loop {
            let reserves: BTreeSet<String> = plan
                .subtasks
                .iter()
                .filter(|s| affected.contains(&s.id))
                .filter_map(|s| match &s.failure_policy {
                    FailurePolicy::Alternate { subtask_id } if !affected.contains(subtask_id) => Some(subtask_id.clone()),
                    _ => None,
                })
                .collect();
            if reserves.is_empty() {
                break;
            }
            affected.extend(with_dependents(plan, reserves));
        }
        let current: Vec<StepRecord> = step_rows(&tx, run_id).await?.into_iter().filter(|r| r.superseded_by.is_none()).collect();
        if matches!(change, Change::Fallback(_)) && profile.steps.get(step_id).is_none_or(|p| p.fallback.is_none()) {
            return Err(RunError::Refused("the step has no fallback profile"));
        }
        if !matches!(change, Change::None) && !current.iter().any(|r| r.step_id == step_id) {
            return Err(RunError::Refused("the step has not been attempted yet"));
        }
        for row in current.iter().filter(|r| affected.contains(&r.step_id)) {
            if row.attempt >= MAX_ATTEMPTS {
                return Err(WorkforceError::Limit("step.attempts").into());
            }
            if !confirmed_side_effects && !repeatable(planner, find(plan, &row.step_id)?) {
                return Err(RunError::Refused("a step with side effects needs a person's confirmation"));
            }
        }
        run.instance.reopen()?;
        let mut cancel = Vec::new();
        for row in current.iter().filter(|r| affected.contains(&r.step_id)) {
            let mut recovery = json!({ "reason": "run again on request", "useFallback": false });
            if let Change::Fallback(decision) = change
                && row.step_id == step_id
            {
                recovery = json!({ "reason": "fallback approved", "useFallback": true });
                emit_decision(&tx, run_id, step_id, "fallback", decision).await?;
            }
            if let Change::Params(params, decision) = change
                && row.step_id == step_id
            {
                let attempt = i32::try_from(row.attempt).unwrap_or(i32::MAX);
                tx.execute(
                    "UPDATE tasks.workplan_step SET \"override\" = $4 WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3",
                    &[&run_id, &row.step_id, &attempt, params],
                )
                .await
                .map_err(ext::postgres_error)?;
                emit_decision(&tx, run_id, step_id, "override", decision).await?;
            }
            supersede(&tx, run_id, row, &recovery).await?;
            if row.state == "WAITING" {
                cancel.push(row.task_id.clone());
            }
        }
        for id in &affected {
            reset(&mut run, plan, id)?;
            run.approved.remove(id);
        }
        save(&tx, run_id, &run, &before).await?;
        tx.commit().await.map_err(ext::postgres_error)?;
        for task_id in cancel {
            if let Err(error) = self.cancel_task(&task_id, now).await {
                log::warn!("could not cancel superseded task {task_id}: {error}");
            }
        }
        Ok(affected.into_iter().collect())
    }

    /// `Stop` is final: a cancelled run cannot be paused or continued.
    async fn set_hold(&self, run_id: &str, hold: Option<Hold>) -> Result<(), RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        let loaded = load(&tx, run_id).await?;
        if is_terminal(&loaded.run.instance.state) {
            return Err(RunError::Refused("the run has ended"));
        }
        if loaded.hold == Some(Hold::Stop) && hold != Some(Hold::Stop) {
            return Err(RunError::Refused("the run is being cancelled"));
        }
        let column = hold.map(|h| to_json(&h)).transpose()?;
        let column = column.as_ref().and_then(Value::as_str);
        tx.execute("UPDATE tasks.workplan_run SET hold = $2, updated_at = now() WHERE run_id = $1::text::uuid", &[&run_id, &column])
            .await
            .map_err(ext::postgres_error)?;
        tx.commit().await.map_err(ext::postgres_error)?;
        Ok(())
    }

    /// Task ids of the attempts that are not finished.
    async fn active_tasks(&self, run_id: &str) -> Result<Vec<String>, RunError> {
        Ok(self.steps(run_id).await?.into_iter().filter(|r| r.superseded_by.is_none() && r.state == "WAITING").map(|r| r.task_id).collect())
    }

    /// Apply finished tasks and submit what became ready. Safe to call at any time and repeatedly.
    pub async fn advance(&self, run_id: &str, planner: &dyn StepPlanner, verifier: &dyn OutputVerifier, now: UtcMs) -> Result<RunReport, RunError> {
        self.step(run_id, planner, verifier, now, false).await
    }

    /// [`WorkforceStore::advance`] after a restart: the results of finished steps are checked again.
    pub async fn resume(&self, run_id: &str, planner: &dyn StepPlanner, verifier: &dyn OutputVerifier, now: UtcMs) -> Result<RunReport, RunError> {
        self.step(run_id, planner, verifier, now, true).await
    }

    async fn step(&self, run_id: &str, planner: &dyn StepPlanner, verifier: &dyn OutputVerifier, now: UtcMs, recheck: bool) -> Result<RunReport, RunError> {
        ext::check_uuid("run_id", run_id)?;
        let mut client = ext::client(&self.store).await?;
        let tx = client.transaction().await.map_err(ext::postgres_error)?;
        if !readable_schema(&tx, run_id).await? {
            let report = self.require_recovery(&tx, run_id).await?;
            tx.commit().await.map_err(ext::postgres_error)?;
            return Ok(report);
        }
        let Loaded { bundle, mut run, hold, profile, depth, project_id, created_by } = load(&tx, run_id).await?;
        let mut report = RunReport {
            state: run.instance.state.clone(),
            submitted: Vec::new(),
            gates: Vec::new(),
            invalidated: Vec::new(),
            blockers: Vec::new(),
            blocked: Vec::new(),
        };
        let stopping = hold == Some(Hold::Stop) && !is_terminal(&run.instance.state);
        let recovering = run.instance.state == WorkPlanState::RecoveryRequired;
        if !is_active(&run.instance.state) && !stopping && !recovering {
            return Ok(report);
        }
        let before = run.clone();
        // results that arrive meanwhile are still taken; the check below puts the state back
        if recovering && hold.is_none() {
            run.instance.transition(WorkPlanState::Running)?;
        }
        let frozen = bundle.frozen.as_ref().ok_or(WorkforceError::Field("frozen"))?;
        let plan = frozen.plan();
        let current: Vec<StepRecord> = step_rows(&tx, run_id).await?.into_iter().filter(|r| r.superseded_by.is_none()).collect();

        // what happened to the tasks
        let mut broken = BTreeSet::new();
        let mut finished = Vec::new();
        let mut lost = Vec::new();
        for row in &current {
            if row.task_id.starts_with(CHILD_PREFIX) {
                if row.state == "WAITING" {
                    match child_state(&tx, &row.task_id).await?.as_deref() {
                        Some("SUCCEEDED") => finished.push((row, None)),
                        Some("FAILED") => finished.push((row, Some(FailureClass::Internal))),
                        Some("CANCELLED") => finished.push((row, Some(FailureClass::UserCancel))),
                        Some(_) => {}
                        None => lost.push(row),
                    }
                }
                continue;
            }
            let intact = || row.output.as_ref().is_some_and(|o| verifier.matches(o));
            match row.state.as_str() {
                "SUCCEEDED" if recheck && !intact() => {
                    broken.insert(row.step_id.clone());
                }
                "WAITING" => match task_state(&tx, &row.task_id).await?.as_deref() {
                    Some("succeeded") if intact() => finished.push((row, None)),
                    Some("succeeded") => {
                        broken.insert(row.step_id.clone());
                    }
                    Some("failed") => finished.push((row, Some(row.failure_class.unwrap_or(FailureClass::Internal)))),
                    Some("cancelled") => finished.push((row, Some(row.failure_class.unwrap_or(FailureClass::UserCancel)))),
                    Some(_) => {}
                    None => lost.push(row),
                },
                _ => {}
            }
        }

        let mut cancel = Vec::new();
        // a task over its time limit is stopped; it counts as a timeout when its worker has ended
        let mut retarget = Vec::new();
        for row in current.iter().filter(|r| r.state == "WAITING" && !r.task_id.starts_with(CHILD_PREFIX)) {
            let Some(own) = profile.steps.get(&row.step_id) else { continue };
            if own.timeout_ms.is_none() && own.fallback.is_none() && own.vram_min_bytes == 0 {
                continue;
            }
            let Some(task) = self.tasks.get(&row.task_id).await? else { continue };
            if task.state == State::Running
                && let Some(limit) = own.timeout_ms
                && task.log.iter().rev().find(|t| t.to == State::Running).is_some_and(|t| now.saturating_sub(t.at) > limit)
            {
                mark_timeout(&tx, run_id, row).await?;
                cancel.push(row.task_id.clone());
            }
            if task.state == State::Blocked
                && hold.is_none()
                && let Some(denied @ Denied::NeverFits { .. }) = task.blocked_by.clone()
            {
                let step = find(plan, &row.step_id)?;
                let primary = planner.plan(step).and_then(|base| requested(base, Some(own)).ok());
                match primary.and_then(|p| next_request(&task.request, &p.request, own, planner.cpu_allowed(step))) {
                    Some((request, fallback)) => retarget.push((row.step_id.clone(), row.attempt, task.id.clone(), task.version, request, fallback)),
                    None => report.blocked.push(ResourceBlock {
                        step_id: row.step_id.clone(),
                        task_id: task.id.clone(),
                        denied,
                        fallback_needs_approval: own.fallback.as_ref().is_some_and(changes_result),
                    }),
                }
            }
        }

        // a lost task of a repeatable step is submitted again under the same id
        for row in lost {
            let step = find(plan, &row.step_id)?;
            match hold {
                Some(Hold::Stop) => finished.push((row, Some(FailureClass::UserCancel))),
                Some(Hold::Pause) => {}
                // a child run is written with its step; without it a person has to look
                None if row.task_id.starts_with(CHILD_PREFIX) => reconcile(&mut run)?,
                None => match planner.plan(step).filter(|_| repeatable(planner, step)).and_then(|base| requested(base, profile.steps.get(&row.step_id)).ok()) {
                    Some(mut task) => {
                        if let Some(request) = asked(row) {
                            task.request = request;
                        }
                        self.submit(&tx, &row.task_id, task, StartMode::WhenResources, now).await?;
                        report.submitted.push(row.task_id.clone());
                    }
                    None => reconcile(&mut run)?,
                },
            }
        }
        if !broken.is_empty() && is_active(&run.instance.state) {
            let affected = with_dependents(plan, broken);
            let rows: Vec<&StepRecord> = current.iter().filter(|r| affected.contains(&r.step_id)).collect();
            let mut safe = true;
            for row in &rows {
                safe &= repeatable(planner, find(plan, &row.step_id)?) && row.attempt < MAX_ATTEMPTS;
            }
            if safe {
                for row in rows {
                    supersede(&tx, run_id, row, &json!({ "reason": "result missing or changed" })).await?;
                    if row.state == "WAITING" {
                        cancel.push(row.task_id.clone());
                    }
                }
                for step_id in &affected {
                    reset(&mut run, plan, step_id)?;
                }
                finished.retain(|(row, _)| !affected.contains(&row.step_id));
                report.invalidated = affected.into_iter().collect();
            } else {
                reconcile(&mut run)?;
            }
        }

        let mut delayed = BTreeMap::new();
        for (row, failure) in finished {
            if hold == Some(Hold::Stop) && failure.is_some() {
                run.subtasks.insert(row.step_id.clone(), SubtaskState::Cancelled);
                finish_row(&tx, run_id, row, "CANCELLED", failure).await?;
                continue;
            }
            if !matches!(run.instance.state, WorkPlanState::Running | WorkPlanState::Waiting { .. }) {
                if hold == Some(Hold::Stop) {
                    run.subtasks.insert(row.step_id.clone(), SubtaskState::Succeeded);
                    finish_row(&tx, run_id, row, "SUCCEEDED", None).await?;
                }
                continue;
            }
            let step = find(plan, &row.step_id)?;
            let operation = planner.operation(step);
            let spare = profile
                .steps
                .get(&row.step_id)
                .and_then(|p| p.fallback.as_ref())
                .is_some_and(|f| !changes_result(f) && !used_fallback(row) && (!f.cpu_only || planner.cpu_allowed(step)));
            if let Some(class) = failure
                && may_retry(class, operation, row.attempt, spare)
            {
                let delay = retry_delay_ms(row.attempt);
                finish_row(&tx, run_id, row, "FAILED", failure).await?;
                let fallback = used_fallback(row) || class == FailureClass::Resource;
                supersede(&tx, run_id, row, &json!({ "reason": "retry", "delayMs": delay, "useFallback": fallback })).await?;
                reset(&mut run, plan, &row.step_id)?;
                delayed.insert(row.step_id.clone(), now.saturating_add(delay));
                continue;
            }
            // a timeout of an operation that may have had an effect is for a person to judge
            let timed_out = failure == Some(FailureClass::Timeout) && retry_rule(operation).reconcile_on_timeout;
            run = self.complete(run, &bundle, row, failure.is_none(), timed_out)?;
            finish_row(&tx, run_id, row, if failure.is_none() { "SUCCEEDED" } else { "FAILED" }, failure).await?;
        }

        if hold == Some(Hold::Stop) && !is_terminal(&run.instance.state) {
            let active: Vec<String> =
                step_rows(&tx, run_id).await?.into_iter().filter(|r| r.superseded_by.is_none() && r.state == "WAITING").map(|r| r.task_id).collect();
            if active.is_empty() {
                for state in run.subtasks.values_mut() {
                    if !matches!(state, SubtaskState::Succeeded | SubtaskState::Failed | SubtaskState::Skipped) {
                        *state = SubtaskState::Cancelled;
                    }
                }
                run.instance.transition(WorkPlanState::Cancelled)?;
            }
            cancel.extend(active);
        }

        let mut missing = false;
        if hold.is_none() && is_active(&run.instance.state) && !available(&bundle, &profile, planner, &run) {
            if run.instance.state == WorkPlanState::Ready || matches!(run.instance.state, WorkPlanState::Waiting { .. }) {
                run.instance.transition(WorkPlanState::Running)?;
            }
            run.instance.transition(WorkPlanState::RecoveryRequired)?;
            missing = true;
        }

        if !missing && hold.is_none() && is_active(&run.instance.state) {
            let mut lineage = ancestor_graphs(&tx, run_id).await?;
            lineage.push(run.graph_digest.clone());
            let fallbacks: BTreeSet<String> = next_uses_fallback(&step_rows(&tx, run_id).await?);
            let collect = || Collect { plan, planner, profile: &profile, fallbacks: &fallbacks, depth, lineage: &lineage, delegated: Vec::new() };
            let mut task_port = collect();
            let mut ai_port = collect();
            let mut gates = Gates::default();
            let dispatched =
                self.director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut task_port, ai_jobs: &mut ai_port, human: &mut gates })?;
            run = dispatched.state;
            report.blockers = dispatched.blockers;
            report.gates = gates.0;
            for delegated in task_port.delegated.into_iter().chain(ai_port.delegated) {
                let start = start_mode(profile.steps.get(&delegated.step_id), delayed.get(&delegated.step_id).copied());
                let origin = Origin { run_id, depth, project_id: &project_id, created_by: &created_by, correlation_id: &run.instance.correlation_id };
                report.submitted.push(self.start_attempt(&tx, &origin, plan, &bundle, delegated, start, now).await?);
            }
        }

        report.state = run.instance.state.clone();
        // rows of finished steps changed even when the run state did not
        if run != before {
            save(&tx, run_id, &run, &before.instance.state).await?;
        }
        tx.commit().await.map_err(ext::postgres_error)?;
        for (step_id, attempt, task_id, version, request, fallback) in retarget {
            self.retarget(run_id, &step_id, attempt, &task_id, version, request, fallback, now).await?;
        }
        // best effort: a superseded attempt's result is refused whether or not it stops
        for task_id in cancel {
            if let Err(error) = self.cancel_task(&task_id, now).await {
                log::warn!("could not cancel superseded task {task_id}: {error}");
            }
        }
        Ok(report)
    }

    fn complete(
        &self,
        run: DirectorRunState,
        bundle: &DirectorPlanBundle,
        row: &StepRecord,
        succeeded: bool,
        timed_out: bool,
    ) -> Result<DirectorRunState, RunError> {
        let digest = sha256_hex(format!("{}\n{}", row.task_id, row.attempt).as_bytes());
        let event = CompletionEvent {
            event_id: format!("evt-{}", digest.get(..32).unwrap_or(&digest)),
            correlation_id: run.instance.correlation_id.clone(),
            causation_id: row.task_id.clone(),
            workplan_id: run.instance.workplan_id.clone(),
            subtask_id: row.step_id.clone(),
            graph_digest: run.graph_digest.clone(),
            succeeded,
            timed_out,
            evidence_refs: row.output.iter().map(|o| format!("sha256:{}", o.sha256)).collect(),
        };
        use cfa4_workforce::ResumeOutcome as Outcome;
        Ok(match self.director.handle_completion(run, bundle, &event)? {
            Outcome::DuplicateIgnored { state }
            | Outcome::Resumed { state, .. }
            | Outcome::Completed { state }
            | Outcome::Failed { state }
            | Outcome::RequiresReconciliation { state } => state,
        })
    }

    async fn submit(&self, tx: &Transaction<'_>, task_id: &str, plan: crate::TaskPlan, start: StartMode, now: UtcMs) -> Result<(), RunError> {
        let new = NewTask {
            id: task_id.to_owned(),
            request: plan.request,
            priority: plan.priority,
            start,
            missed: MissedStart::RunLate,
            resumable: plan.resumable,
            time_zone: None,
            batch_key: None,
        };
        match self.tasks.submit_in(tx, new, now).await {
            // the id names run, step and attempt, so an existing task is this very request
            Ok(_) | Err(StoreError::Queue { error: QueueError::DuplicateId { .. } }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    async fn start_attempt(
        &self,
        tx: &Transaction<'_>,
        origin: &Origin<'_>,
        plan: &WorkPlan,
        bundle: &DirectorPlanBundle,
        delegated: Delegated,
        start: StartMode,
        now: UtcMs,
    ) -> Result<String, RunError> {
        let Delegated { step_id, work } = delegated;
        let run_id = origin.run_id;
        let step = find(plan, &step_id)?;
        let key = step.idempotency_key.clone().ok_or(WorkforceError::Idempotency)?;
        let row = tx
            .query_one("SELECT COALESCE(MAX(attempt), 0) FROM tasks.workplan_step WHERE run_id = $1::text::uuid AND step_id = $2", &[&run_id, &step_id])
            .await
            .map_err(ext::postgres_error)?;
        let last: i32 = row.try_get(0).map_err(ext::query_error)?;
        let attempt = last.saturating_add(1);
        if u32::try_from(attempt).unwrap_or(u32::MAX) > MAX_ATTEMPTS {
            return Err(WorkforceError::Limit("step.attempts").into());
        }
        let digest = sha256_hex(format!("{key}\n{run_id}\n{attempt}").as_bytes());
        let task_id = match &work {
            Work::Task(_) => format!("wf-{}", digest.get(..32).unwrap_or(&digest)),
            Work::Child(_) => format!("{CHILD_PREFIX}{}", uuid_from(&digest)),
        };

        let mut upstream = BTreeMap::new();
        for dependency in &step.depends_on {
            let row = tx
                .query_opt(
                    "SELECT output_ref->>'sha256' FROM tasks.workplan_step WHERE run_id = $1::text::uuid AND step_id = $2 AND superseded_by IS NULL \
                     ORDER BY attempt DESC LIMIT 1",
                    &[&run_id, dependency],
                )
                .await
                .map_err(ext::postgres_error)?;
            let sha: Option<String> = match row {
                Some(row) => row.try_get(0).map_err(ext::query_error)?,
                None => None,
            };
            upstream.insert(dependency.clone(), sha);
        }
        // a person's parameters stay with every later attempt of the step
        let previous = tx
            .query_opt(
                "SELECT \"override\" FROM tasks.workplan_step WHERE run_id = $1::text::uuid AND step_id = $2 ORDER BY attempt DESC LIMIT 1",
                &[&run_id, &step_id],
            )
            .await
            .map_err(ext::postgres_error)?;
        let override_params: Option<Value> = match previous {
            Some(row) => row.try_get(0).map_err(ext::query_error)?,
            None => None,
        };
        let input_digest = match &override_params {
            Some(params) => digest_of(&(&step.inputs, &upstream, params))?,
            None => digest_of(&(&step.inputs, &upstream))?,
        };
        let selected = bundle.bindings.iter().find(|b| b.subtask_id == step_id).map(|b| b.decision.decision_digest.clone());
        let step_digest = digest_of(&(step, selected))?;

        let mut asked_for = None;
        match work {
            Work::Task(chosen) => {
                let variant = if chosen.fallback { "fallback" } else { "primary" };
                asked_for = Some(json!({ "requested": to_json(&chosen.task.request)?, "variant": variant, "precision": chosen.precision }));
                self.submit(tx, &task_id, chosen.task, start, now).await?;
            }
            Work::Child(child) => {
                let (bundle, profile) = *child;
                let new = NewRun {
                    run_id: task_id.trim_start_matches(CHILD_PREFIX),
                    bundle: &bundle,
                    profile: &profile,
                    project_id: origin.project_id,
                    created_by: origin.created_by,
                    correlation_id: origin.correlation_id,
                };
                let parent = Parent { run_id, step_id: &step_id, depth: origin.depth.saturating_add(1) };
                Box::pin(self.insert_run(tx, &new, Some(parent))).await?;
            }
        }
        tx.execute(
            "INSERT INTO tasks.workplan_step (run_id, step_id, attempt, step_digest, input_digest, idempotency_key, task_id, state, \"override\", recovery) \
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, 'WAITING', $8, $9)",
            &[&run_id, &step_id, &attempt, &step_digest, &input_digest, &key, &task_id, &override_params, &asked_for],
        )
        .await
        .map_err(ext::postgres_error)?;
        Ok(task_id)
    }

    /// Ask again for a task that never fits, with a smaller request.
    #[allow(clippy::too_many_arguments)]
    async fn retarget(
        &self,
        run_id: &str,
        step_id: &str,
        attempt: u32,
        task_id: &str,
        version: u64,
        request: Request,
        fallback: bool,
        now: UtcMs,
    ) -> Result<(), RunError> {
        let variant = if fallback { "fallback" } else { "primary" };
        let asked_for = json!({ "requested": to_json(&request)?, "variant": variant });
        self.tasks.unblock(task_id, version, request, now).await?;
        let attempt = i32::try_from(attempt).unwrap_or(i32::MAX);
        let client = ext::client(&self.store).await?;
        client
            .execute(
                "UPDATE tasks.workplan_step SET recovery = COALESCE(recovery, '{}'::jsonb) || $4 WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3",
                &[&run_id, &step_id, &attempt, &asked_for],
            )
            .await
            .map_err(ext::postgres_error)?;
        Ok(())
    }

    async fn cancel_task(&self, task_id: &str, now: UtcMs) -> Result<(), StoreError> {
        // a child run is stopped by its own hold; its next advance ends it
        if let Some(child) = task_id.strip_prefix(CHILD_PREFIX) {
            let client = ext::client(&self.store).await?;
            client
                .execute(
                    "UPDATE tasks.workplan_run SET hold = 'stop', updated_at = now() \
                     WHERE run_id = $1::text::uuid AND state NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED')",
                    &[&child],
                )
                .await
                .map_err(ext::postgres_error)?;
            return Ok(());
        }
        match self.tasks.get(task_id).await? {
            Some(task) if !task.state.is_terminal() => self.tasks.cancel(task_id, task.version, now).await.map(drop),
            _ => Ok(()),
        }
    }
}

/// Where a child run hangs.
struct Parent<'a> {
    run_id: &'a str,
    step_id: &'a str,
    depth: u16,
}

/// The run a step is started from.
struct Origin<'a> {
    run_id: &'a str,
    depth: u16,
    project_id: &'a str,
    created_by: &'a str,
    correlation_id: &'a str,
}

fn empty_report(state: WorkPlanState) -> RunReport {
    RunReport { state, submitted: Vec::new(), gates: Vec::new(), invalidated: Vec::new(), blockers: Vec::new(), blocked: Vec::new() }
}

/// A UUID made of a digest, so that the same attempt always names the same child run.
fn uuid_from(digest: &str) -> String {
    let part = |from: usize, to: usize| digest.get(from..to).unwrap_or_default();
    format!("{}-{}-7{}-8{}-{}", part(0, 8), part(8, 12), part(13, 16), part(17, 20), part(20, 32))
}

/// Whether every step still to start can run here.
fn available(bundle: &DirectorPlanBundle, profile: &RunProfile, planner: &dyn StepPlanner, run: &DirectorRunState) -> bool {
    let Some(frozen) = bundle.frozen.as_ref() else { return false };
    frozen
        .plan()
        .subtasks
        .iter()
        .filter(|s| s.node_type == NodeType::Action)
        .filter(|s| matches!(run.subtasks.get(&s.id), Some(SubtaskState::Pending | SubtaskState::Ready)))
        .all(|step| match profile.steps.get(&step.id).and_then(|p| p.subworkflow.as_ref()) {
            Some(child) => planner.child(child).is_some(),
            None => {
                let provider = bundle.bindings.iter().find(|b| b.subtask_id == step.id).and_then(|b| match &b.decision.outcome {
                    RoutingOutcome::Selected { selected } => Some(selected.provider_id.as_str()),
                    _ => None,
                });
                planner.available(step, provider)
            }
        })
}

async fn readable_schema(tx: &Transaction<'_>, run_id: &str) -> Result<bool, RunError> {
    let row = tx
        .query_opt("SELECT state_schema FROM tasks.workplan_run WHERE run_id = $1::text::uuid FOR UPDATE", &[&run_id])
        .await
        .map_err(ext::postgres_error)?
        .ok_or_else(|| RunError::NotFound(run_id.to_owned()))?;
    let schema: i32 = row.try_get(0).map_err(ext::query_error)?;
    // schema 1 is the only one so far; the previous one joins here when a second exists
    Ok(u32::try_from(schema).is_ok_and(|s| s == RUN_STATE_SCHEMA))
}

async fn readable_schema_of(client: &tokio_postgres::Client, run_id: &str) -> Result<bool, RunError> {
    let row = client
        .query_opt("SELECT state_schema FROM tasks.workplan_run WHERE run_id = $1::text::uuid", &[&run_id])
        .await
        .map_err(ext::postgres_error)?
        .ok_or_else(|| RunError::NotFound(run_id.to_owned()))?;
    let schema: i32 = row.try_get(0).map_err(ext::query_error)?;
    Ok(u32::try_from(schema).is_ok_and(|s| s == RUN_STATE_SCHEMA))
}

async fn child_state(tx: &Transaction<'_>, task_id: &str) -> Result<Option<String>, RunError> {
    let child = task_id.trim_start_matches(CHILD_PREFIX);
    let row = tx.query_opt("SELECT state FROM tasks.workplan_run WHERE run_id = $1::text::uuid", &[&child]).await.map_err(ext::postgres_error)?;
    Ok(match row {
        Some(row) => Some(row.try_get(0).map_err(ext::query_error)?),
        None => None,
    })
}

/// Graph digests of the runs above `run_id`.
async fn ancestor_graphs(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<String>, RunError> {
    let rows = tx
        .query(
            "WITH RECURSIVE up AS ( \
                 SELECT parent_run_id, 0 AS hops FROM tasks.workplan_run WHERE run_id = $1::text::uuid \
                 UNION ALL SELECT r.parent_run_id, up.hops + 1 FROM tasks.workplan_run r JOIN up ON r.run_id = up.parent_run_id WHERE up.hops < 4 \
             ) SELECT r.graph_digest FROM tasks.workplan_run r JOIN up ON r.run_id = up.parent_run_id",
            &[&run_id],
        )
        .await
        .map_err(ext::postgres_error)?;
    rows.iter().map(|r| r.try_get(0).map_err(|e| ext::query_error(e).into())).collect()
}

/// The frozen definition of a run, without its state: readable whatever the state schema.
async fn load_definition(tx: &Transaction<'_>, run_id: &str) -> Result<(DirectorPlanBundle, RunProfile, String), RunError> {
    let row = tx
        .query_opt(
            "SELECT plan, bindings, profile, profile_digest, graph_digest, project_uuid FROM tasks.workplan_run \
             WHERE run_id = $1::text::uuid FOR UPDATE",
            &[&run_id],
        )
        .await
        .map_err(ext::postgres_error)?
        .ok_or_else(|| RunError::NotFound(run_id.to_owned()))?;
    let corrupt = |detail: String| RunError::Corrupt { run_id: run_id.to_owned(), detail };
    let json_column = |index: usize| row.try_get::<_, Value>(index).map_err(|e| corrupt(e.to_string()));
    let text_column = |index: usize| row.try_get::<_, String>(index).map_err(|e| corrupt(e.to_string()));

    let plan: WorkPlan = serde_json::from_value(json_column(0)?).map_err(|e| corrupt(e.to_string()))?;
    let stored: StoredBundle = serde_json::from_value(json_column(1)?).map_err(|e| corrupt(e.to_string()))?;
    let profile: RunProfile = serde_json::from_value(json_column(2)?).map_err(|e| corrupt(e.to_string()))?;
    profile.validate_against(&plan).map_err(|e| corrupt(e.to_string()))?;
    if profile.digest()? != text_column(3)? {
        return Err(corrupt("profile digest mismatch".to_owned()));
    }
    let frozen = FrozenWorkPlan::freeze(plan).map_err(|e| corrupt(e.to_string()))?;
    let graph = text_column(4)?;
    if frozen.graph_digest() != graph {
        return Err(corrupt("graph digest mismatch".to_owned()));
    }
    for binding in &stored.bindings {
        binding.decision.verify_digest().map_err(|e| corrupt(e.to_string()))?;
    }
    let bundle = DirectorPlanBundle {
        classification: stored.classification,
        graph_digest: Some(graph),
        capability_digest: Some(frozen.capability_digest().to_owned()),
        policy_digest: Some(frozen.policy_digest().to_owned()),
        frozen: Some(frozen),
        bindings: stored.bindings,
        blockers: stored.blockers,
    };
    Ok((bundle, profile, text_column(5)?))
}

/// States in which a run moves without a person's decision.
fn is_active(state: &WorkPlanState) -> bool {
    matches!(state, WorkPlanState::Ready | WorkPlanState::Running | WorkPlanState::Waiting { .. })
}

/// Something may have happened outside CFA4: stop and let a person decide.
fn reconcile(run: &mut DirectorRunState) -> Result<(), WorkforceError> {
    if is_active(&run.instance.state) {
        run.instance.transition(WorkPlanState::RequiresReconciliation)?;
    }
    Ok(())
}

fn repeatable(planner: &dyn StepPlanner, step: &Subtask) -> bool {
    retry_rule(planner.operation(step)).automatic_retry
}

fn find<'a>(plan: &'a WorkPlan, step_id: &str) -> Result<&'a Subtask, WorkforceError> {
    plan.subtasks.iter().find(|s| s.id == step_id).ok_or_else(|| WorkforceError::MissingRef(step_id.to_owned()))
}

/// `steps` and everything that depends on them, directly or not.
fn with_dependents(plan: &WorkPlan, mut steps: BTreeSet<String>) -> BTreeSet<String> {
    loop {
        let more: Vec<String> =
            plan.subtasks.iter().filter(|s| !steps.contains(&s.id) && s.depends_on.iter().any(|d| steps.contains(d))).map(|s| s.id.clone()).collect();
        if more.is_empty() {
            return steps;
        }
        steps.extend(more);
    }
}

fn to_json(value: &impl Serialize) -> Result<Value, WorkforceError> {
    serde_json::to_value(value).map_err(|e| WorkforceError::Parse(e.to_string()))
}

/// The run state as stored, refused when over its bound.
fn state_doc(run: &DirectorRunState) -> Result<Value, WorkforceError> {
    let bytes = RunStateDocument::new(run.clone()).to_bytes()?;
    serde_json::from_slice(&bytes).map_err(|e| WorkforceError::Parse(e.to_string()))
}

fn state_columns(state: &WorkPlanState) -> Result<(String, Option<String>), WorkforceError> {
    let value = to_json(state)?;
    let name = value.get("state").and_then(Value::as_str).ok_or(WorkforceError::Field("state"))?.to_owned();
    Ok((name, value.get("reason").and_then(Value::as_str).map(str::to_owned)))
}

/// Who decided what, for the audit trail; no parameter values.
async fn emit_decision(tx: &Transaction<'_>, run_id: &str, step_id: &str, kind: &str, decision: &HumanDecision) -> Result<(), RunError> {
    let data = json!({
        "runId": run_id,
        "stepId": step_id,
        "kind": kind,
        "decision": decision.decision,
        "decidedBy": decision.decided_by,
        "decidedAt": decision.decided_at,
        "policyVersion": decision.policy_version,
    });
    ext::emit_event(tx, run_id, &format!("{SUBJECT_PREFIX}.decision"), SCHEMA_ID, &data).await?;
    Ok(())
}

async fn emit_state(tx: &Transaction<'_>, run_id: &str, state: &WorkPlanState) -> Result<(), RunError> {
    let (name, reason) = state_columns(state)?;
    let subject = format!("{SUBJECT_PREFIX}.{}", name.to_ascii_lowercase());
    ext::emit_event(tx, run_id, &subject, SCHEMA_ID, &json!({ "runId": run_id, "state": name, "waitReason": reason })).await?;
    Ok(())
}

/// Load and lock a run; everything read from the database is checked again.
async fn load(tx: &Transaction<'_>, run_id: &str) -> Result<Loaded, RunError> {
    let (bundle, profile, project_id) = load_definition(tx, run_id).await?;
    let row = tx
        .query_one("SELECT state_doc, hold, depth, created_by FROM tasks.workplan_run WHERE run_id = $1::text::uuid", &[&run_id])
        .await
        .map_err(ext::postgres_error)?;
    let corrupt = |detail: String| RunError::Corrupt { run_id: run_id.to_owned(), detail };
    let document: Value = row.try_get(0).map_err(|e| corrupt(e.to_string()))?;
    let bytes = serde_json::to_vec(&document).map_err(|e| corrupt(e.to_string()))?;
    // an unknown state schema keeps its own error: it is a version problem, not damage
    let run = RunStateDocument::from_slice(&bytes)?.run;
    if Some(&run.graph_digest) != bundle.graph_digest.as_ref() {
        return Err(corrupt("graph digest mismatch".to_owned()));
    }
    let hold: Option<String> = row.try_get(1).map_err(|e| corrupt(e.to_string()))?;
    let hold = hold.map(|h| serde_json::from_value(Value::String(h))).transpose().map_err(|e| corrupt(e.to_string()))?;
    let depth: i16 = row.try_get(2).map_err(|e| corrupt(e.to_string()))?;
    let depth = u16::try_from(depth).map_err(|e| corrupt(e.to_string()))?;
    let created_by = row.try_get(3).map_err(|e| corrupt(e.to_string()))?;
    Ok(Loaded { bundle, run, profile, project_id, hold, depth, created_by })
}

async fn task_state(tx: &Transaction<'_>, task_id: &str) -> Result<Option<String>, RunError> {
    let row = tx.query_opt("SELECT state FROM tasks.task WHERE id = $1", &[&task_id]).await.map_err(ext::postgres_error)?;
    Ok(match row {
        Some(row) => Some(row.try_get(0).map_err(ext::query_error)?),
        None => None,
    })
}

async fn step_rows(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<StepRecord>, RunError> {
    let rows = tx
        .query(
            "SELECT step_id, attempt, task_id, state, step_digest, input_digest, output_ref, superseded_by, failure_class, \"override\", recovery FROM tasks.workplan_step \
             WHERE run_id = $1::text::uuid ORDER BY step_id, attempt",
            &[&run_id],
        )
        .await
        .map_err(ext::postgres_error)?;
    let mut steps = Vec::with_capacity(rows.len());
    for row in rows {
        let attempt: i32 = row.try_get(1).map_err(ext::query_error)?;
        let superseded: Option<i32> = row.try_get(7).map_err(ext::query_error)?;
        let output: Option<Value> = row.try_get(6).map_err(ext::query_error)?;
        steps.push(StepRecord {
            step_id: row.try_get(0).map_err(ext::query_error)?,
            attempt: u32::try_from(attempt).unwrap_or(0),
            task_id: row.try_get(2).map_err(ext::query_error)?,
            state: row.try_get(3).map_err(ext::query_error)?,
            step_digest: row.try_get(4).map_err(ext::query_error)?,
            input_digest: row.try_get(5).map_err(ext::query_error)?,
            output: output.map(serde_json::from_value).transpose().map_err(|e| RunError::Corrupt { run_id: run_id.to_owned(), detail: e.to_string() })?,
            superseded_by: superseded.and_then(|v| u32::try_from(v).ok()),
            failure_class: row
                .try_get::<_, Option<String>>(8)
                .map_err(ext::query_error)?
                .map(|c| serde_json::from_value(Value::String(c)))
                .transpose()
                .map_err(|e| RunError::Corrupt { run_id: run_id.to_owned(), detail: e.to_string() })?,
            override_params: row.try_get(9).map_err(ext::query_error)?,
            recovery: row.try_get(10).map_err(ext::query_error)?,
        });
    }
    Ok(steps)
}

async fn supersede(tx: &Transaction<'_>, run_id: &str, row: &StepRecord, recovery: &Value) -> Result<(), RunError> {
    let attempt = i32::try_from(row.attempt).unwrap_or(i32::MAX);
    tx.execute(
        "UPDATE tasks.workplan_step SET superseded_by = $4, recovery = COALESCE(recovery, '{}'::jsonb) || $5, finished_at = COALESCE(finished_at, now()) \
         WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3",
        &[&run_id, &row.step_id, &attempt, &attempt.saturating_add(1), recovery],
    )
    .await
    .map_err(ext::postgres_error)?;
    Ok(())
}

async fn finish_row(tx: &Transaction<'_>, run_id: &str, row: &StepRecord, state: &str, failure: Option<FailureClass>) -> Result<(), RunError> {
    let attempt = i32::try_from(row.attempt).unwrap_or(i32::MAX);
    let code = failure.map(|_| "task_failed");
    let class = failure.map(class_name).transpose()?;
    tx.execute(
        "UPDATE tasks.workplan_step SET state = $4, failure_code = COALESCE(failure_code, $5), failure_class = $6, finished_at = now() \
         WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3",
        &[&run_id, &row.step_id, &attempt, &state, &code, &class],
    )
    .await
    .map_err(ext::postgres_error)?;
    Ok(())
}

fn class_name(class: FailureClass) -> Result<String, WorkforceError> {
    to_json(&class)?.as_str().map(str::to_owned).ok_or(WorkforceError::Field("failure_class"))
}

/// The failure class narrows, the retry matrix decides (plan 7.1). A resource failure needs the
/// fallback profile, which the scheduler integration (W2) brings.
fn may_retry(class: FailureClass, operation: OperationType, attempt: u32, spare_fallback: bool) -> bool {
    let timed_out = match class.retry_allowance() {
        RetryAllowance::IfMatrixAllows => false,
        RetryAllowance::OnlyWithoutSideEffect if matches!(operation, OperationType::ReadOnly | OperationType::Deterministic) => true,
        RetryAllowance::OnlyWithFallback if spare_fallback => false,
        RetryAllowance::OnlyWithoutSideEffect | RetryAllowance::OnlyWithFallback | RetryAllowance::Never => return false,
    };
    admit_retry(RetryRequest { operation, attempt, has_idempotency_key: true, resource_ok: true, timed_out }).is_ok()
}

/// The request an attempt was submitted with.
fn asked(row: &StepRecord) -> Option<Request> {
    serde_json::from_value(row.recovery.as_ref()?.get("requested")?.clone()).ok()
}

fn used_fallback(row: &StepRecord) -> bool {
    row.recovery.as_ref().and_then(|r| r.get("variant")).and_then(Value::as_str) == Some("fallback")
}

/// The steps whose last attempt was set aside for the fallback profile. Rows come oldest first.
fn next_uses_fallback(rows: &[StepRecord]) -> BTreeSet<String> {
    let latest: BTreeMap<&str, &StepRecord> = rows.iter().map(|r| (r.step_id.as_str(), r)).collect();
    latest
        .into_values()
        .filter(|r| r.superseded_by.is_some() && r.recovery.as_ref().and_then(|v| v.get("useFallback")).and_then(Value::as_bool) == Some(true))
        .map(|r| r.step_id.clone())
        .collect()
}

async fn mark_timeout(tx: &Transaction<'_>, run_id: &str, row: &StepRecord) -> Result<(), RunError> {
    let attempt = i32::try_from(row.attempt).unwrap_or(i32::MAX);
    tx.execute(
        "UPDATE tasks.workplan_step SET failure_class = $4, failure_code = 'time_limit' WHERE run_id = $1::text::uuid AND step_id = $2 AND attempt = $3",
        &[&run_id, &row.step_id, &attempt, &class_name(FailureClass::Timeout)?],
    )
    .await
    .map_err(ext::postgres_error)?;
    Ok(())
}

/// Puts a step back to `PENDING` so that the Director may delegate it again.
fn reset(run: &mut DirectorRunState, plan: &WorkPlan, step_id: &str) -> Result<(), WorkforceError> {
    if let Some(state) = run.subtasks.get_mut(step_id) {
        *state = SubtaskState::Pending;
    }
    run.forget_step(step_id);
    if let Some(key) = &find(plan, step_id)?.idempotency_key {
        run.dispatched_keys.remove(key);
    }
    Ok(())
}

fn is_terminal(state: &WorkPlanState) -> bool {
    matches!(state, WorkPlanState::Succeeded | WorkPlanState::Failed | WorkPlanState::Cancelled)
}

/// Write the run state and, when the state changed, its event.
async fn save(tx: &Transaction<'_>, run_id: &str, run: &DirectorRunState, before: &WorkPlanState) -> Result<(), RunError> {
    let (state, wait_reason) = state_columns(&run.instance.state)?;
    tx.execute(
        "UPDATE tasks.workplan_run SET state = $2, wait_reason = $3, state_doc = $4, version = version + 1, updated_at = now() \
         WHERE run_id = $1::text::uuid",
        &[&run_id, &state, &wait_reason, &state_doc(run)?],
    )
    .await
    .map_err(ext::postgres_error)?;
    if &run.instance.state != before {
        emit_state(tx, run_id, &run.instance.state).await?;
    }
    Ok(())
}

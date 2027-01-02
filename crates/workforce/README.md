# cfa4-workforce

Layer L2. F1 contracts, F2 Competency Router and F3a Orchestration Director core of [`CFA4-ORCHESTRATION-WORKFORCE-001`](https://github.com/ubuntuokos/CFA4-Plans) (FINAL 1.0): immutable `WorkPlan/v1`, allowlisted condition operators, `boundary` / `human_gate` separation, the durable `WAITING` / resume state machine, the secret-free event/trace envelope, the TOML Workforce Registry, the deterministic Competency Router, and LLM-free intent decomposition with pure L2 delegation ports.

The crate is pure: no database, no UI, no HTTP/LLM client, no sandbox, no cross-repo crate dependency. It does **not** implement the Media Production Director (F4) or live `cfa4-tasks` / `cfa4-ai-jobs` wiring (F3b). It does not duplicate `cfa4-ai-jobs` `AgentManifest`, `ApprovalPort` or `Handoff`; those are referenced by id. There is no `ModelRouter` or `AgentExecutor` trait. The router and Director do not call `cfa4-tasks`, `cfa4-ai-model-registry` or `cfa4-route`; callers pass authority snapshots. In-memory `mock` ports are test doubles, not a durable queue or store.

## Modules

- `workplan`: `cfa4.work-plan/v1` parse, DAG (cycle / missing ref), F1–F4 base node types vs later-phase `parallel` / `aggregate` / `retry` / `timeout`, template pinning, SHA-256 `graph_digest` / `capability_digest` / `policy_digest` with fail-closed verification, immutable [`FrozenWorkPlan`].
- `condition`: allowlisted AST (`eq`, `ne`, `in`, `contains`, `gt`, `gte`, `lt`, `lte`, `exists`, `and`, `or`, `not`). Unknown operators, shell/script/eval and template injection are refused.
- `language`: the 35 supported language codes; the router filters by language in the capability stage (`WF_ROUTE_LANGUAGE`): a task that names a language only reaches candidates whose manifest `languages` list it. A missing or empty `languages` list means the candidate is language-independent and the language filter does not exclude it (FINAL 1.3 decision 12). A listed set that misses the requested language is excluded; there is no silent fallback to English. A block caused only by language is the language-not-covered card.
- `capability`: routing matches only a canonical `capability.id` from `docs/ai/capability-map.toml`. A dotted or short name counts only when the map assigns it to exactly one id. An unmapped name is not selectable.
- `DelegatedAiJobRequest` carries the capability asked for, the selected implementation and the optional job class, seed, device and language (N3); the WorkPlan does not carry class, seed or device yet, so the Director leaves them empty. The `cfa4-workforce-ai` adapter turns the request into an `AiJobSpec` (decision digest in `route_decision`).
- `cfa4-workforce-ai` also joins `TaskDelegationPort` to `cfa4-tasks` (N3b): a planner gives the resources, the adapter names the task `wf-<idempotency key>` and starts it `WhenResources`; a step with no plan is rejected.  `QueueSink` is the live sink over a `cfa4-tasks` `Queue` (N3c); a task id the queue already holds counts as accepted. The live `AiJobSink` (N3d) is `cfa4_ai_runner::live_sink::LiveAiJobSink` (L5: it writes `ai.job` and runs the job with the runner).
- Shared hostile-input corpus: `docs/ai/hostile-inputs/generic.json` is loaded by `tests/hostile_corpus.rs` here and in `cfa4-ai-jobs`; every case must be refused by the parser (N11, no shared crate).
- `mapping`: total mapping of the `cfa4-tasks` queue state to the WorkPlan subtask state (`TaskQueueState`, `subtask_state_for`); the mirror enum is checked against `cfa4_tasks::State` by `python/tests/test_ai_workforce_mapping.py`. Only `ai-runner` retries an AI job; the idempotency key, `task_id` and `cache_key` are never converted into one another.
- `state`: `DRAFT` … `CANCELLED` including `WAITING(WaitReason)` (`approval`, `resource_lease`, `user_input`, `external_event`; a subtask waiting for a dependency is `PENDING`, not `WAITING`), guard table, idempotent completion by `event_id` + `correlation_id` + `causation_id`.
- `retry`: operation-type retry matrix, including the AI-job row (the outer layer never retries an AI job; `ai-runner` keeps `MAX_ATTEMPTS = 3`); timeout of external/irreversible work yields `REQUIRES_RECONCILIATION`.
- `human`: R5.12 — only [`ActorKind::Human`] can satisfy a `human_gate`; a `boundary` cannot be skipped.
- `event`: `WorkforceEventEnvelope` / `TraceRecord` aligned with the `tasks.outbox` Canonical Envelope, plus `workplan_id` / `workplan_version` / `subtask_id`. Secrets and media blobs are refused.
- `registry`: `cfa4.workforce-role/v1` TOML parser and in-memory [`WorkforceRegistry`]. Forbidden authorities, capability/anti-capability overlap and injection strings are refused.
- `digest`: deterministic idempotency key `parent_task_id + step_reference + input_digest + graph_version`.
- `router`: 11-step Competency Router. Hard filters run in fixed order and fail closed; soft ranking uses static versioned weights (`cfa4.competency-router.policy/v1`) and candidate-id tie-breaking. Default mode is `RECOMMEND`. `AUTO` requires an audited explicit opt-in.
- Skills (AC-29, FINAL 1.3): the optional `skills` allow-list of a role manifest (full lowercase `input_sha256`, at most 64, no duplicates, omitted when empty) and the request fields `required_skills` / `skill_projection` (caller-supplied read-only `skill.state` view). A requested skill needs an allow-listed role, an `ACCEPTED` projection and a `report_id`; anything else excludes the candidate in the evidence stage and a user override cannot lift it. `DecisionRecord.skill_basis` records `input_sha256`, `report_id` and state of every requested skill (left out without a skill request, so older digests stay the same). The crate does not depend on `cfa4-skills`.
- `decision`: secret-free [`DecisionRecord`] with SHA-256 `decision_digest`, exclusions, ranked alternatives, fallback trace and `user_override`.
- `snapshot`: platform, security, admission, model, evidence and runtime snapshots consumed by the router.
- `director`: F3a [`OrchestrationDirector`] — intent intake, deterministic WorkPlan decomposition, direct creative / single-domain delegation, CompetencyRouter step binding, dispatch / resume / summarize.
- `ports`: `TaskDelegationPort`, `AiJobDelegationPort`, `HumanApprovalPort`. Synchronous, object-safe, no DB.
- `mock`: in-memory test adapters for the ports.
- `error`: [`WorkforceError`] with stable `WF_*` codes.

## Routing outcomes

`Selected`, `Blocked`, `WaitForResourceAdmission`, `UserDecisionRequired`, `HumanApprovalRequired`, `Escalation`.

Anti-capability, forbidden authority, platform/licence, security, local-first and `QUARANTINED`/`REJECTED` evidence cannot be overridden. Fallback is only a predeclared manifest candidate with the same output contract and verified evidence. Quality downgrade and media-engine CPU-headroom AI fallback are never silent.

## Director (F3a)

- Manual editing never requires the Director.
- Purely creative intent delegates directly to `creative-workflow-engine` with no Media Production Director intermediate.
- Cross-domain intent produces an immutable `WorkPlan/v1` DAG with pinned digests and per-step `DecisionRecord`s.
- Single-level handoff only (`handoff_depth` ≤ 1). Nested spawn is fail-closed.
- Forbidden scopes (§3.2) are refused in types and tests.
- Live durable delegation is F3b.

## Validation and conditions

`validation` holds the `cfa4.validation-report/v1` report. It is untrusted step output: bounded,
strictly parsed, and its declared verdict must follow from its checks. A mandatory `SKIP` or two
executors that disagree give `ASK`; a model check counts only with evidence and only when a
different model produced the result.

`Director::record_validation` keeps the assessed verdict of a step. A `condition` node is
evaluated over the verdicts of its direct dependencies (`verdict`, `steps.<id>.verdict`); the
branch not taken is `SKIPPED` without failing the run. A missing, `ASK` or `SKIP` verdict makes the
node wait for a person.

## Stable codes

| Code | Refusal |
|---|---|
| `WF_PARSE` | not JSON/TOML, or a field has the wrong shape |
| `WF_UNKNOWN_FIELD` | a field this version does not know |
| `WF_TOO_LARGE` / `WF_TRUNCATED` | hostile size or incomplete document |
| `WF_VERSION` / `WF_FIELD` / `WF_LIMIT` | kind, field or bound |
| `WF_CYCLE` / `WF_MISSING_REF` / `WF_DUPLICATE_ID` | DAG |
| `WF_DIGEST_MISMATCH` / `WF_TEMPLATE_UNPINNED` | fail-closed digest / adaptive pin |
| `WF_CONDITION_OPERATOR` / `WF_CODE_INJECTION` | allowlist / injection |
| `WF_SECRET` / `WF_MEDIA_BLOB` | workflow state |
| `WF_INVALID_TRANSITION` / `WF_WAIT_REASON` / `WF_CORRELATION` / `WF_DUPLICATE_EVENT` | state / resume |
| `WF_HUMAN_ONLY` / `WF_BOUNDARY_BYPASS` / `WF_NODE_PHASE` | gates and phase |
| `WF_FORBIDDEN_AUTHORITY` / `WF_CAPABILITY_OVERLAP` | registry |
| `WF_RETRY_FORBIDDEN` / `WF_RECONCILIATION_REQUIRED` / `WF_IDEMPOTENCY` | retry matrix |
| `WF_ROUTING` / `WF_AUTO_UNAUTHORIZED` / `WF_OVERRIDE_REJECTED` | Competency Router |
| `WF_HANDOFF_DEPTH` / `WF_FORBIDDEN_SCOPE` / `WF_AMBIGUOUS_INTENT` | Director intake |
| `WF_GRAPH_DIGEST` / `WF_DELEGATION` | Director resume / ports |

## Limits

WorkPlan and role manifest: 256 KiB. Event: 64 KiB. At most 256 subtasks, graph depth 32.

Time: media time is `cfa4_time::Tick`; calendar timestamps are RFC 3339 parsed with `chrono` (R5.10).
- **Media Production roles (F4, first part):** `roles/media-production/*.toml` hold the six non-overlapping logical roles of the Media Production Director (production manager, editorial supervisor, VFX/3D technical supervisor, caption/localization supervisor, technical delivery supervisor, technical QC supervisor). `tests/media_production_roles.rs` checks that they load, stay in `KNOWN_DOMAINS`, only recommend and never duplicate a creative role. The creative branch stays one delegated domain; no creative engine is built. The VFX/3D and caption/localization supervisors have their own Director domains (`vfx-3d`, `localization`; capabilities `vfx.*`, `captions.*`); in a cross-domain WorkPlan their steps run in parallel before the editorial step.

# cfa4-workforce

Layer L2. F1 contracts and F2 Competency Router of [`CFA4-ORCHESTRATION-WORKFORCE-001`](https://github.com/ubuntuokos/CFA4-Plans) (FINAL 1.0): immutable `WorkPlan/v1`, allowlisted condition operators, `boundary` / `human_gate` separation, the durable `WAITING` / resume state machine, the secret-free event/trace envelope, the TOML Workforce Registry, and the deterministic Competency Router.

The crate is pure: no database, no UI, no HTTP/LLM client, no sandbox, no cross-repo crate dependency. It does **not** implement the Director (F3) or the Media Production Director (F4). It does not duplicate `cfa4-ai-jobs` `AgentManifest`, `ApprovalPort` or `Handoff`; those are referenced by id. There is no `ModelRouter` or `AgentExecutor` trait. The router does not call `cfa4-tasks`, `cfa4-ai-model-registry` or `cfa4-route`; callers pass authority snapshots.

## Modules

- `workplan`: `cfa4.work-plan/v1` parse, DAG (cycle / missing ref), F1–F4 base node types vs later-phase `parallel` / `aggregate` / `retry` / `timeout`, template pinning, SHA-256 `graph_digest` / `capability_digest` / `policy_digest` with fail-closed verification, immutable [`FrozenWorkPlan`].
- `condition`: allowlisted AST (`eq`, `ne`, `in`, `contains`, `gt`, `gte`, `lt`, `lte`, `exists`, `and`, `or`, `not`). Unknown operators, shell/script/eval and template injection are refused.
- `state`: `DRAFT` … `CANCELLED` including `WAITING(WaitReason)` (`approval`, `resource_lease`, `user_input`, `external_event`, `dependency`), guard table, idempotent completion by `event_id` + `correlation_id` + `causation_id`.
- `retry`: six-row operation-type retry matrix; timeout of external/irreversible work yields `REQUIRES_RECONCILIATION`.
- `human`: R5.12 — only [`ActorKind::Human`] can satisfy a `human_gate`; a `boundary` cannot be skipped.
- `event`: `WorkforceEventEnvelope` / `TraceRecord` aligned with the `tasks.outbox` Canonical Envelope, plus `workplan_id` / `workplan_version` / `subtask_id`. Secrets and media blobs are refused.
- `registry`: `cfa4.workforce-role/v1` TOML parser. Forbidden authorities, capability/anti-capability overlap and injection strings are refused.
- `digest`: deterministic idempotency key `parent_task_id + step_reference + input_digest + graph_version`.
- `router`: 11-step Competency Router. Hard filters run in fixed order and fail closed; soft ranking uses static versioned weights (`cfa4.competency-router.policy/v1`) and candidate-id tie-breaking. Default mode is `RECOMMEND`. `AUTO` requires an audited explicit opt-in.
- `decision`: secret-free [`DecisionRecord`] with SHA-256 `decision_digest`, exclusions, ranked alternatives, fallback trace and `user_override`.
- `snapshot`: platform, security, admission, model, evidence and runtime snapshots consumed by the router.
- `error`: [`WorkforceError`] with stable `WF_*` codes.

## Routing outcomes

`Selected`, `Blocked`, `WaitForResourceAdmission`, `UserDecisionRequired`, `HumanApprovalRequired`, `Escalation`.

Anti-capability, forbidden authority, platform/licence, security, local-first and `QUARANTINED`/`REJECTED` evidence cannot be overridden. Fallback is only a predeclared manifest candidate with the same output contract and verified evidence. Quality downgrade and media-engine CPU-headroom AI fallback are never silent.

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

## Limits

WorkPlan and role manifest: 256 KiB. Event: 64 KiB. At most 256 subtasks, graph depth 32.

Time: media time is `cfa4_time::Tick`; calendar timestamps are RFC 3339 parsed with `chrono` (R5.10).

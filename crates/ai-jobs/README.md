# cfa4-ai-jobs

Layer L2. The execution layer of the AI region (plan: [`docs/plans/CFA4-AI-JOBS-001.md`](../../docs/plans/CFA4-AI-JOBS-001.md)). Status: **WP2 + WP4** (types, manifest validation, planning for the queue and the tool host port; no database, no engine, no approval store).

The crate touches no database, no model file, no sandbox and no inference engine. Storage, approval and output budget are ports, and the engine binds the real types (D-A, D-C, D-I). It depends only on AI-repository crates (`cfa4-ai-runtime-api`, `cfa4-tasks`). The engine side of the tool host lives in the AI repository's engine (`crates/engine/src/ai_tools.rs`: `run()`, `EngineToolHost`, `HUMAN_ONLY`, the `AgentHost` sandbox profile).

- `job`: `AiJobSpec` (the `ai.job` row: `capability`, `implementation`, `task_id`, `route_decision`). The task id is `<prefix>-<uuid>-<n>` (`make_task_id`, `parse_task_id`), like `IndexJob` in `cfa4-tasks`.
- `agent`: `AgentManifest` (TOML; `version`, `role`, `instruction`, `model`, `tools`, `limits`), loaded with `AgentManifest::from_toml(text, known_tools)`; `Limits`; `AgentStage` with numbered checkpoints (`number`, `from_number`, `after_checkpoint`), like `IndexStage`.
- `step`: `Step` (observation, `InferenceResponse`, `ToolCall`, `ToolResult`); `Step::parse_json` treats the text as hostile (size bound, unknown fields refused).
- `plan`: `paths_from_manifest` reads the worker manifest `paths` (v5; v7 `validated.golden.worst`, or flat `goldenWorst`), `plan_job` calls `cfa4_tasks::plan::plan`, and `Disposition::from_plan` maps the decision: `Run` → queue `running`, `Wait` → `waiting`, `NeedsApproval` → `PENDING_REVIEW` (`approval_status`), `Unavailable` and `InvalidPaths` → `blocked` with the reason. `Disposition::queue_state` gives the queue state.
- `tool`: the `ToolHost` port (`needs_approval(tool)`, `call(tool, input, approved) -> ToolResult`); the engine binds the real command registry (`crates/engine/src/ai_tools.rs` in the AI repository, WP4, D-B).
- `error`: `AiJobsError` and `code()`, the stable code callers match on.

## Stable codes (WP1–WP2)

| Code | Refusal |
|---|---|
| `AIJOB_MANIFEST_PARSE` | not TOML, or a field has the wrong shape |
| `AIJOB_MANIFEST_UNKNOWN_FIELD` | a field this version does not know |
| `AIJOB_MANIFEST_UNKNOWN_TOOL` | a tool id not in the given catalog |
| `AIJOB_MANIFEST_DUPLICATE_TOOL` | the same tool id twice |
| `AIJOB_MANIFEST_MODEL_MISSING` | the `model` field is absent or empty |
| `AIJOB_MANIFEST_VERSION` | not `version = 1` |
| `AIJOB_MANIFEST_FIELD` | a field is missing, empty or too long |
| `AIJOB_MANIFEST_LIMIT` | a limit is outside its range |
| `AIJOB_MANIFEST_TOO_LARGE` | over 256 KiB |
| `AIJOB_JOB_TASK_ID` | the task id is not `<prefix>-<uuid>-<n>` |
| `AIJOB_JOB_FIELD` | a job field is missing, empty or not a valid name |
| `AIJOB_JOB_ROUTE_TOO_LARGE` | `route_decision` is over 64 KiB |
| `AIJOB_STEP_PARSE` | step JSON is invalid or has an unknown field |
| `AIJOB_STEP_TOO_LARGE` | step JSON is over 1 MiB |
| `AIJOB_STEP_INVALID` | a step field is inconsistent (number 0, result without call, too long) |
| `AIJOB_PLAN_MANIFEST_TOO_LARGE` | worker manifest JSON is over 1 MiB |
| `AIJOB_PLAN_MANIFEST_PARSE` | worker manifest JSON is invalid or has no usable `paths` list |

Test: `cargo test -p cfa4-ai-jobs`.

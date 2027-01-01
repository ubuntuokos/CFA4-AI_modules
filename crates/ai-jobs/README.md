# cfa4-ai-jobs

Layer L2. The execution layer of the AI region (plan: [`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-JOBS-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-JOBS-001.md)). Status: **WP6** (types, manifest validation, planning for the queue, the decision loop, the tool host port, the step-level approval port and the one-level handoff; no database, no engine, no approval store). The engine side of the tool host lives in the AI repository's engine (`crates/engine/src/ai_tools.rs`: `run()`, `EngineToolHost`, `HUMAN_ONLY`, the `AgentHost` sandbox profile). The human-only `ai.job.approve` command (the only writer of `APPROVED`) lives in the editor engine (`crates/engine/src/commands.rs`, `Session.approvals`, `cfa4-approval` `ApprovalLedger`, ADR-0026).

The crate touches no database, no model file, no sandbox and no inference engine. Storage, approval and output budget are ports, and the engine binds the real types (D-A, D-C, D-I). It depends only on AI-repository crates (`cfa4-ai-runtime-api`, `cfa4-tasks`, `cfa4-audit`).

- `job`: `AiJobSpec` (the `ai.job` row: `capability`, `implementation`, `task_id`, `route_decision`). The task id is `<prefix>-<uuid>-<n>` (`make_task_id`, `parse_task_id`), like `IndexJob` in `cfa4-tasks`.
- `agent`: `AgentManifest` (TOML; `version`, `role`, `instruction`, `model`, `tools`, `limits`), loaded with `AgentManifest::from_toml(text, known_tools)`; `Limits`; `AgentStage` with numbered checkpoints (`number`, `from_number`, `after_checkpoint`), like `IndexStage`.
- `step`: `Step` (observation, `InferenceResponse`, `ToolCall`, `ToolResult`); `Step::parse_json` treats the text as hostile (size bound, unknown fields refused).
- `plan`: `paths_from_manifest` reads the worker manifest `paths` (v5; v7 `validated.golden.worst`, or flat `goldenWorst`), `plan_job` calls `cfa4_tasks::plan::plan`, and `Disposition::from_plan` maps the decision: `Run` → queue `running`, `Wait` → `waiting`, `NeedsApproval` → `PENDING_REVIEW` (`approval_status`), `Unavailable` and `InvalidPaths` → `blocked` with the reason. `Disposition::queue_state` gives the queue state.
- `tool`: the `ToolHost` port (`needs_approval(tool)`, `call(tool, input, approved) -> ToolResult`); the engine binds the real command registry (`crates/engine/src/ai_tools.rs` in the AI repository, WP4, D-B).
- `run`: `run_job` drives the model over `InferenceRuntime::submit`/`submit_stream`/`cancel_job` (stream mode collects the stream with `collect_stream`), enforces the manifest limits, calls tools through `ToolHost`, and sends every finished step, its checkpoint (the step count) and its audit event to `JobJournal`. A writing tool call (`ToolHost::needs_approval`) goes through `ApprovalPort` first: only an `APPROVED` decision passes `approved = true`; rejection or expiry ends the run (`AIJOB_APPROVAL_REJECTED`, `AIJOB_APPROVAL_EXPIRED`). `RunInput` (`approval: Option<&dyn ApprovalPort>`), `RunOutcome` (`Finished`/`Cancelled`/`Queued`). `run_job_with_policy` runs the same loop under a `TaskClassPolicy`: the `admit` gate runs before any checkpoint and before any submit. A queued GPU-bound class returns `RunOutcome::Queued { reason }`, a refused one is `AIJOB_CPU_PROHIBITED`, and a CPU decision sends the requests with `DevicePreference::CpuOnly`. `run_job` delegates with the default policy.
- `approval`: the approval port (D-G, D-I, AC-15): `ApprovalStatus` (the `cfa4-approval` states and names), `ApprovalDecision` (`Approved`, `Rejected`, `Expired`, `Cancelled`), `ApprovalRequest` (`task_id`, `version` = the step number, `tool`, `input`), `ApprovalPort` (`request_review` puts the step in `PENDING_REVIEW`, `decision` waits for the person or the deadline). The port has no method that writes `APPROVED`: the crate can never approve itself. License acceptance is not on this path.
- `handoff` (WP6, D3, AC-07): `Handoff` (the one-level payload: `state`, `responsibility`, `return_to`), `RunRecord` (mirrors the `tasks.run_history` row: `task_id`, `implementation`, `path`, `hardware`, `input_bytes`, `duration_ms`, `peak_ram_bytes`, `peak_vram_bytes`; same bounds as `TaskStore::record_run`), `RunHistory` port (`record_run`), `HandoffRuns` (`first`, `second`, `path`, `hardware`) and `handoff_run`. The first run is recorded in `run_history`, its audit chain is closed by one `ai.job.handoff` event (the state, responsibility and return, linked to the last step event with `AuditChain::continue_after`), then the second run starts from the handoff state as its observation and is recorded too. A cancelled first run is recorded, but writes no handoff event and starts no second run. The WP7 adapter binds `RunHistory` to `TaskStore::record_run`.
- `class` (AI-F2 WP1, S3): `JobProfile` (the three job classes `Preview` / `Background` / `Final`, pinned `seed` and `params` in every class, model and input SHA-256, resource needs; `validate()` bounds every field; `cache_key()` is the SHA-256 over all of it **including the class**, so a preview never shares a key with a final; `new_task()` makes the non-resumable `cfa4-tasks` task, the model hash is the batch key), `JobPhase` and `PhaseLog` (`pending → preparing_model → loading → running → finishing → succeeded`, `failed`/`cancelled` from any non-terminal phase, bounded history), `FailureKind` with `retryable()` (only worker crash, timeout and database outage, at most `MAX_ATTEMPTS`; integrity, licence, security, invalid input and OOM never repeat on their own). Persistence of the phases in `ai.job` is a later step.
- `store`: the `JobJournal` port (write-behind, never blocks, never fails; the `TaskJournal` contract, D-A) and `Checkpoint` (`task_id`, `stage`, `step`).
- `audit`: `AuditChain` builds the `cfa4-audit` hash chain (`seq`, `prev_hash`, `hash`); one `ai.job.step` event per finished step (its `approval` field carries the person's decision when the step needed one; a refused review writes one `ai.job.approval` event), no clock in it (AC-12).
- `audio` (AUDIO-LAYER F3): `AudioCapability` (`tts`/`vad`/`align`/`voice_design`/`sfx_gen`) walks the existing `JobPhase` (`preparing_model → loading → running → finishing`). `AudioJobProvenance` (AC-17) is stored through `ProvenanceStore`; F3 ships `InMemoryProvenanceStore` (PostgreSQL waits for #334, ADR 0025). `accept_license` and `start_model_download` succeed only for `Caller::GuiGesture` (R5.12).
- `chain` (J9, AC-17…AC-19): `AiPlan`/`PlanNode`/`ChainStage` (Analysis → Proposal → Preview → Apply, `depends_on`, `Chunk`), `validate()` (cycle, unknown/self/duplicate/later-stage dependency, Preview needs a Proposal, Apply needs a Preview and is unique and not chunked, bounded sizes), `order()` and `run_plan`: one `ai.job.node` audit event per node, the `NodeExecutor` port returns the asset reference, the `ApplyPort` is the engine's project side. Apply reads the project version first: a changed project without an approval port ends as `PlanOutcome::Stale` (nothing written), with one a person decides (`ai.apply` review); the Apply must be exactly one undo step.
- `cache` (J10, AC-20, AC-21): `CacheKey::compute` extends `JobProfile::cache_key` with the model revision, worker and protocol version, precision, `AnalysisScope` (`frame|window|clip|generative`, range in `Tick`) and the `MediaDecl` (colour space, format) and the `project_uuid` (two projects never share a result); no timestamp or path is a component. `CachePort` is the `cache` schema (the WP7 adapter binds it), `CachingExecutor` wraps a `NodeExecutor`: a hit does not run the worker; a failing or unusable cache is a miss. A missing media declaration is refused (`AIJOB_MEDIA_DECL`), never converted silently; the conversion is the media bridge's job.
- `prepare` (J11, AC-22): `ModelCheckPort` (what the model manager knows: present file hash, format, `modelscan` verdict, licence state, one-time acceptance; no download and no acceptance method), `prepare_model` (absent/discontinued → `Suggest` card only; hash mismatch, wrong format, quarantine or never scanned → `Blocked`; a missing or unknown licence → `NeedsAcceptance` with a warning, never a block; accepted → `Ready`), `prepare_job` (moves the `PhaseLog`: `Ready` → `Loading`, `Blocked` → `Failed`/`ModelIntegrity`, the rest keeps `PreparingModel`), and `RoutePort`/`route_capability` (what would run and why, nothing executed, no silent substitute). The acceptance is written elsewhere (human-only, R5.12).
- `resource` (J12, AC-23, AC-24): `OomLadder`/`LadderStep`/`run_with_ladder` (on out-of-memory the next step is tried; the result-preserving steps — smaller batch, tiling with overlap, chunk, offload to RAM — are automatic, the result-changing ones — lower precision, lower resolution, other runner, other model — are applied only after a person approves them through the approval port; every step is an `ai.job.ladder*` audit event; an exhausted ladder is `AIJOB_OOM_EXHAUSTED`), `DeviceId`/`gpu_request` (names the device in the `cfa4-tasks` `GpuRequest`; the VRAM ledger stays the `Manager`'s), and `CpuPolicy`/`decide_cpu_path`/`record_cpu_decision` (busy GPU + manifest-proven CPU path: silent wait up to the configurable threshold, default 2 minutes, then a card or, if the person allowed it for the capability, a switch **with a notice**; there is no silent switch).
- `report` (J13, AC-25): what the interface sees. `ResumeRecord::done_for` (a paused job resumes from the assets of its finished nodes; unknown nodes and the Apply node are refused), `ProgressCaps`/`offer_progress` (progress and preview only when the worker's handshake says it can give them), `OutlookReport::of` (the time as a range plus the category by the person's two thresholds, the path and whether it is not the reference path, from the `cfa4-tasks` `Plan`), `MarkedResult` (the "AI-modified" mark, always true; `aiModified: false` is refused, so the mark cannot be removed), `JobErrorCode` (`oom`, `invalid_input`, `model_error`, `model_missing`, `unsupported`, `protocol`, `crash`, as in the SDK host report; `from_failure`), `Diagnostics`/`record_diagnostics` (VRAM peak and worker error in the audit chain, text cleaned and cut) and `JobView` (the camelCase fields `tasks.list` shows).
- `cpu_policy` (MRM MR-04, AC-08; D4): `OperationClass`, `CpuInference` (`allowed`/`prohibited`), `TaskClassPolicy` (the `ai.task_class_policy` rows; audio, text and translation allowed, GPU-bound and unknown classes prohibited), `decide`/`admit` (queues or refuses a GPU-bound class without an eligible accelerator, with a reason; audio keeps the CPU exception) and `audio_runtime_config` (`allow_cpu_fallback: true`). The gate runs on the execution path: `run_audio_job_with_policy` asks `admit` before any phase change; a queued job stays `pending` and nothing is submitted, a refused job is `AIJOB_CPU_PROHIBITED`.
- `error`: `AiJobsError` and `code()`, the stable code callers match on.

## Stable codes (WP1–WP6, J9–J13)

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
| `AIJOB_STEP_LIMIT` | the run reached `max_steps` |
| `AIJOB_WALL_TIME` | the run reached `wall_time_ms` |
| `AIJOB_TOOL_BUDGET` | the run reached `max_tool_calls` |
| `AIJOB_OUTPUT_BUDGET` | the run spent more than `max_output_tokens` |
| `AIJOB_TOOL_DENIED` | the model asked for a tool outside the manifest's allowlist |
| `AIJOB_APPROVAL_REQUIRED` | a writing tool call needs approval, and no approval port is given |
| `AIJOB_APPROVAL_REJECTED` | a person rejected the step's writing tool call |
| `AIJOB_APPROVAL_EXPIRED` | the step's approval request expired before a person decided |
| `AIJOB_PLAN_PARSE` | the plan is not valid JSON, or a field is unknown or has the wrong shape |
| `AIJOB_PLAN_TOO_LARGE` | the plan has too many nodes or is larger than 256 KiB |
| `AIJOB_PLAN_INVALID` | an invalid name, duplicate id, bad dependency, bad stage order, bad chunk, or the Apply rules broken |
| `AIJOB_PLAN_CYCLE` | the plan's dependencies form a cycle |
| `AIJOB_ASSET_REF` | a node returned (or a resume carried) an empty, too long or control-character asset reference |
| `AIJOB_CACHE_KEY` | the job spec, scope or a key text is invalid, so no cache key can be made |
| `AIJOB_MEDIA_DECL` | the colour/format declaration is empty, too long or not printable |
| `AIJOB_MODEL_CHECK` | the model port failed, the job is not in `PreparingModel`, or a route choice has no reason |
| `AIJOB_OOM_EXHAUSTED` | every ladder step was tried and the job still did not fit |
| `AIJOB_RESOURCE_SETTING` | an invalid device id, ladder order or GPU wait |
| `AIJOB_REPORT` | a resume record names an unknown node or the Apply node |
| `AIJOB_APPLY_UNDO_STEPS` | the Apply made a number of undo steps other than 1 |
| `AIJOB_APPROVAL` | the approval ledger refused the request or the decision |
| `AIJOB_HANDOFF_FIELD` | a handoff field is empty, not a valid name or too long |
| `AIJOB_RUN_RECORD` | a run_history record field is empty or too long |
| `AIJOB_HISTORY` | the run history port refused the record |
| `AIJOB_RUNTIME` | the inference runtime failed the request (not a cancellation) |
| `AIJOB_AUDIT` | an audit event is not in the canonical form |
| `AIJOB_CPU_PROHIBITED` | a GPU-bound operation class has no eligible accelerator and CPU inference is prohibited (AC-08) |

AUDIO-LAYER F4: `AudioCapability::AudioAsr` maps to `InferenceTask::AudioTranscription` (`asr`).

AUDIO-LAYER M6: `AudioJobProvenance` may carry optional `consent_id` and `audit_hash` for clone / conversion jobs.

Test: `cargo test -p cfa4-ai-jobs`.

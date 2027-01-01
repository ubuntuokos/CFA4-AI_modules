//! Migrations: one way in every mode, one step back (PG-001 §9).
//!
//! Each component (`tasks`, `ai`, `cache`, `mi`, `train`, `ctx`, `pmem`) has an ordered list of steps; a step is
//! an `up` and a `down` SQL text applied in one transaction together with its row in
//! `cfa4_store.migration`. The steps are embedded in the binary, never read from disk.

use deadpool_postgres::Object;

use crate::role;
use crate::{Store, StoreError};

pub struct Step {
    pub version: u32,
    pub up: &'static str,
    pub down: &'static str,
}

/// Every component and its steps, in the order they are applied.
pub fn components() -> &'static [(&'static str, &'static [Step])] {
    &[("tasks", TASKS), ("ai", AI), ("cache", CACHE), ("mi", MI), ("train", TRAIN), ("ctx", CTX), ("pmem", PMEM)]
}

const TASKS: &[Step] = &[
    Step {
        version: 1,
        up: r#"
CREATE SCHEMA tasks;
-- one row per task: the indexed columns the scheduler selects on, and the whole task as the queue
-- keeps it (`doc`); times are UTC milliseconds like `cfa4_tasks::UtcMs`
CREATE TABLE tasks.task (
    id text PRIMARY KEY CHECK (length(id) BETWEEN 1 AND 256),
    state text NOT NULL,
    class_rank smallint NOT NULL,
    priority smallint NOT NULL,
    submitted_at bigint NOT NULL,
    start_at bigint,
    lease_owner text,
    lease_until bigint,
    version bigint NOT NULL,
    doc jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX task_open ON tasks.task (class_rank, priority DESC, submitted_at)
    WHERE state IN ('scheduled', 'queued', 'waiting', 'running');
-- append-only state log
CREATE TABLE tasks.transition (
    task_id text NOT NULL REFERENCES tasks.task (id) ON DELETE CASCADE,
    seq bigint NOT NULL,
    from_state text NOT NULL,
    to_state text NOT NULL,
    at bigint NOT NULL,
    by_actor text NOT NULL,
    reason text NOT NULL,
    PRIMARY KEY (task_id, seq)
);
-- Event Fabric outbox (cfa4.execution.job.*), published by a separate relay
CREATE TABLE tasks.outbox (
    id bigserial PRIMARY KEY,
    task_id text NOT NULL,
    subject text NOT NULL,
    event jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    published_at timestamptz
);
CREATE INDEX outbox_unpublished ON tasks.outbox (id) WHERE published_at IS NULL;
"#,
        down: "DROP SCHEMA tasks CASCADE;",
    },
    Step {
        version: 2,
        // the scheduler also expires the lease of a task whose worker died while cancelling (ACS-7)
        up: "DROP INDEX tasks.task_open;
CREATE INDEX task_open ON tasks.task (class_rank, priority DESC, submitted_at)
    WHERE state IN ('scheduled', 'queued', 'waiting', 'running', 'cancelling');",
        down: "DROP INDEX tasks.task_open;
CREATE INDEX task_open ON tasks.task (class_rank, priority DESC, submitted_at)
    WHERE state IN ('scheduled', 'queued', 'waiting', 'running');",
    },
    Step {
        version: 3,
        // P5: wall-clock times are `timestamptz`. The task ids stay `text`: the queue's ids are chosen by
        // its callers (`export-1`, ...) and are not UUIDs, so the uuid half of D-5 is not applied here.
        up: "ALTER TABLE tasks.task ALTER COLUMN submitted_at TYPE timestamptz USING to_timestamp(submitted_at / 1000.0);
ALTER TABLE tasks.task ALTER COLUMN start_at TYPE timestamptz USING to_timestamp(start_at / 1000.0);
ALTER TABLE tasks.task ALTER COLUMN lease_until TYPE timestamptz USING to_timestamp(lease_until / 1000.0);
ALTER TABLE tasks.transition ALTER COLUMN at TYPE timestamptz USING to_timestamp(at / 1000.0);",
        down: "ALTER TABLE tasks.task ALTER COLUMN submitted_at TYPE bigint USING (extract(epoch from submitted_at) * 1000)::bigint;
ALTER TABLE tasks.task ALTER COLUMN start_at TYPE bigint USING (extract(epoch from start_at) * 1000)::bigint;
ALTER TABLE tasks.task ALTER COLUMN lease_until TYPE bigint USING (extract(epoch from lease_until) * 1000)::bigint;
ALTER TABLE tasks.transition ALTER COLUMN at TYPE bigint USING (extract(epoch from at) * 1000)::bigint;",
    },
    Step {
        version: 4,
        // PG-001 §4.3: the start rule, finished stages, estimates and finished runs of a task
        up: r#"
CREATE TABLE tasks.schedule (
    task_id text PRIMARY KEY REFERENCES tasks.task (id) ON DELETE CASCADE,
    mode text NOT NULL CHECK (mode IN ('now', 'resource', 'at', 'at_resource')),
    start_at timestamptz,
    time_zone text CHECK (length(time_zone) <= 64),
    if_missed text NOT NULL CHECK (if_missed IN ('delay', 'next_slot', 'ask'))
);
INSERT INTO tasks.schedule (task_id, mode, start_at, time_zone, if_missed)
    SELECT id,
           CASE doc #>> '{start,mode}' WHEN 'whenResources' THEN 'resource' WHEN 'at' THEN 'at' WHEN 'atWithResources' THEN 'at_resource' ELSE 'now' END,
           start_at, doc ->> 'timeZone',
           CASE doc ->> 'missed' WHEN 'nextSlot' THEN 'next_slot' WHEN 'askUser' THEN 'ask' ELSE 'delay' END
    FROM tasks.task;
CREATE TABLE tasks.checkpoint (
    task_id text NOT NULL REFERENCES tasks.task (id) ON DELETE CASCADE,
    stage bigint NOT NULL CHECK (stage >= 0),
    cache_key text CHECK (length(cache_key) BETWEEN 1 AND 256),
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, stage)
);
CREATE TABLE tasks.estimate (
    id bigserial PRIMARY KEY,
    task_id text NOT NULL REFERENCES tasks.task (id) ON DELETE CASCADE,
    min_s bigint NOT NULL CHECK (min_s >= 0),
    max_s bigint NOT NULL CHECK (max_s >= min_s),
    confidence text NOT NULL CHECK (confidence IN ('low', 'medium')),
    basis text NOT NULL CHECK (basis IN ('measurement', 'history', 'manifest')),
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX estimate_task ON tasks.estimate (task_id, id DESC);
-- what finished runs really cost; the estimator learns from it
CREATE TABLE tasks.run_history (
    id bigserial PRIMARY KEY,
    task_id text NOT NULL,
    implementation text NOT NULL CHECK (length(implementation) BETWEEN 1 AND 128),
    path text NOT NULL CHECK (length(path) <= 128),
    hardware text NOT NULL CHECK (length(hardware) <= 256),
    input_bytes bigint NOT NULL CHECK (input_bytes >= 0),
    duration_ms bigint NOT NULL CHECK (duration_ms >= 0),
    peak_ram_bytes bigint NOT NULL CHECK (peak_ram_bytes >= 0),
    peak_vram_bytes bigint NOT NULL CHECK (peak_vram_bytes >= 0),
    finished_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX run_history_impl ON tasks.run_history (implementation, hardware, id DESC);
"#,
        down: "DROP TABLE tasks.run_history, tasks.estimate, tasks.checkpoint, tasks.schedule;",
    },
    Step {
        version: 5,
        // D-3: the outbox row carries the whole Event Fabric Canonical Envelope with a UUIDv7
        // `event_id` that never changes on a repeat (EF §5.3); `tasks.uuid7()` makes one in SQL
        up: r#"
CREATE FUNCTION tasks.uuid7() RETURNS uuid LANGUAGE sql VOLATILE AS $f$
    SELECT encode(
        set_bit(set_bit(
            overlay(uuid_send(gen_random_uuid()) PLACING substring(int8send((extract(epoch FROM clock_timestamp()) * 1000)::bigint) FROM 3) FROM 1 FOR 6),
            52, 1), 53, 1),
        'hex')::uuid
$f$;
ALTER TABLE tasks.outbox ADD COLUMN event_id uuid NOT NULL DEFAULT tasks.uuid7();
ALTER TABLE tasks.outbox ADD CONSTRAINT outbox_event_id_key UNIQUE (event_id);
"#,
        down: "ALTER TABLE tasks.outbox DROP COLUMN event_id;
DROP FUNCTION tasks.uuid7();",
    },
    Step {
        version: 6,
        // the engine's in-memory queue, written behind by the application: one row per task of a
        // session, never read by the scheduler (`tasks.task` stays the queue of the database)
        up: r#"
CREATE TABLE tasks.session_task (
    session text NOT NULL CHECK (length(session) BETWEEN 1 AND 64),
    id text NOT NULL CHECK (length(id) BETWEEN 1 AND 256),
    state text NOT NULL CHECK (length(state) BETWEEN 1 AND 32),
    version bigint NOT NULL CHECK (version >= 0),
    doc jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (session, id)
);
CREATE INDEX session_task_updated ON tasks.session_task (updated_at);
"#,
        down: "DROP TABLE tasks.session_task;",
    },
    Step {
        version: 7,
        // CFA4-DONOR-UPSTASH-WORKFLOW-001 W1: the durable WorkPlan run (`cfa4-workforce-store`);
        // one row per run and one per step attempt, results by reference only
        up: r#"
CREATE TABLE tasks.workplan_run (
    run_id uuid PRIMARY KEY,
    workplan_id text NOT NULL CHECK (length(workplan_id) BETWEEN 1 AND 256),
    workplan_version bigint NOT NULL CHECK (workplan_version >= 0),
    graph_digest text NOT NULL CHECK (length(graph_digest) = 64),
    capability_digest text NOT NULL CHECK (length(capability_digest) = 64),
    policy_digest text NOT NULL CHECK (length(policy_digest) = 64),
    plan jsonb NOT NULL,
    bindings jsonb NOT NULL,
    profile jsonb NOT NULL,
    profile_digest text NOT NULL CHECK (length(profile_digest) = 64),
    state_schema integer NOT NULL,
    state text NOT NULL CHECK (length(state) BETWEEN 1 AND 32),
    wait_reason text,
    state_doc jsonb NOT NULL,
    hold text CHECK (hold IN ('pause', 'stop')),
    parent_run_id uuid REFERENCES tasks.workplan_run (run_id),
    parent_step_id text,
    depth smallint NOT NULL DEFAULT 0 CHECK (depth BETWEEN 0 AND 2),
    project_uuid text NOT NULL CHECK (length(project_uuid) BETWEEN 1 AND 256),
    created_by text NOT NULL CHECK (length(created_by) BETWEEN 1 AND 256),
    version bigint NOT NULL CHECK (version >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX workplan_run_open ON tasks.workplan_run (created_at)
    WHERE state NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED');
CREATE TABLE tasks.workplan_step (
    run_id uuid NOT NULL REFERENCES tasks.workplan_run (run_id) ON DELETE CASCADE,
    step_id text NOT NULL CHECK (length(step_id) BETWEEN 1 AND 256),
    attempt integer NOT NULL CHECK (attempt BETWEEN 1 AND 16),
    step_digest text NOT NULL CHECK (length(step_digest) = 64),
    input_digest text NOT NULL CHECK (length(input_digest) = 64),
    idempotency_key text NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 256),
    task_id text NOT NULL CHECK (length(task_id) BETWEEN 1 AND 256),
    state text NOT NULL CHECK (length(state) BETWEEN 1 AND 32),
    output_ref jsonb,
    "override" jsonb,
    failure_class text,
    failure_code text CHECK (length(failure_code) <= 128),
    failure_detail text CHECK (octet_length(failure_detail) <= 4096),
    recovery jsonb,
    superseded_by integer,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    PRIMARY KEY (run_id, step_id, attempt)
);
CREATE UNIQUE INDEX workplan_step_task ON tasks.workplan_step (task_id);
"#,
        down: "DROP TABLE tasks.workplan_step, tasks.workplan_run;",
    },
];

const AI: &[Step] = &[
    Step {
        version: 1,
        up: r#"
CREATE SCHEMA ai;
-- the AI part of one queue task: what was asked, which implementation ran, how the route was
-- decided, and the project version Preview and Apply were made against (no foreign key into
-- `tasks`: every schema has one migration owner, PG-001 §6)
CREATE TABLE ai.job (
    id uuid PRIMARY KEY,
    task_id text NOT NULL UNIQUE CHECK (length(task_id) BETWEEN 1 AND 256),
    capability text NOT NULL CHECK (length(capability) BETWEEN 1 AND 128),
    implementation text NOT NULL CHECK (length(implementation) BETWEEN 1 AND 128),
    route_decision jsonb NOT NULL,
    preview_project_version text CHECK (length(preview_project_version) <= 256),
    apply_project_version text CHECK (length(apply_project_version) <= 256),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX job_capability ON ai.job (capability, created_at DESC);
-- the one model registry (D-7); the weights are files, never rows (CFA4 does not ship models)
CREATE TABLE ai.model (
    id uuid PRIMARY KEY,
    sha256 text NOT NULL UNIQUE CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    family text NOT NULL CHECK (length(family) BETWEEN 1 AND 128),
    revision text NOT NULL CHECK (length(revision) <= 128),
    variant text NOT NULL CHECK (length(variant) <= 128),
    format text NOT NULL CHECK (length(format) BETWEEN 1 AND 64),
    source text NOT NULL CHECK (length(source) <= 1024),
    license_code text NOT NULL CHECK (length(license_code) <= 256),
    license_weights text NOT NULL CHECK (length(license_weights) <= 256),
    license_training_data text NOT NULL CHECK (length(license_training_data) <= 256),
    license_output text NOT NULL CHECK (length(license_output) <= 256),
    path text CHECK (length(path) <= 4096),
    state text NOT NULL CHECK (state IN ('known', 'downloading', 'ready', 'broken', 'removed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE ai.model_use (
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    capability text NOT NULL CHECK (length(capability) BETWEEN 1 AND 128),
    PRIMARY KEY (model_id, capability)
);
-- the user's one-time acceptance of a model's terms; `project_ref` is empty for "everywhere"
CREATE TABLE ai.license_acceptance (
    id uuid PRIMARY KEY,
    implementation text NOT NULL CHECK (length(implementation) BETWEEN 1 AND 128),
    weight_sha256 text NOT NULL CHECK (weight_sha256 ~ '^[0-9a-f]{64}$'),
    project_ref text NOT NULL DEFAULT '' CHECK (length(project_ref) <= 4096),
    accepted_at timestamptz NOT NULL DEFAULT now(),
    commercial_warning text NOT NULL DEFAULT '' CHECK (length(commercial_warning) <= 4096),
    UNIQUE (implementation, weight_sha256, project_ref)
);
"#,
        down: "DROP SCHEMA ai CASCADE;",
    },
    Step {
        version: 2,
        // CFA4-MM-PG-KOTES-001 (approved 2026-12-12): the registry follows the model manager. A model is
        // several files (`model_artifact`), its licence has the four parts `weights, dataset, code,
        // dependencies`, the state has 14 values, and the user's stores and where each file lies are
        // kept (`model_store`, `model_placement`). Nothing in v1 held live data, so the two v1 model
        // tables are replaced.
        up: r#"
DROP TABLE ai.model_use;
DROP TABLE ai.model;
CREATE TABLE ai.model (
    id uuid PRIMARY KEY,
    model_key text NOT NULL UNIQUE CHECK (length(model_key) BETWEEN 1 AND 128),
    family text NOT NULL CHECK (length(family) BETWEEN 1 AND 128),
    revision text NOT NULL CHECK (length(revision) <= 128),
    source_url text NOT NULL CHECK (length(source_url) <= 2048),
    source_trust text NOT NULL CHECK (source_trust IN ('canonical', 'validated', 'attributed', 'unverified', 'blocked')),
    source_status text NOT NULL CHECK (source_status IN ('ok', 'temporarily_unreachable', 'permanently_unreachable', 'discontinued', 'archived', 'withdrawn')),
    license_weights text NOT NULL CHECK (length(license_weights) <= 256),
    license_dataset text NOT NULL CHECK (length(license_dataset) <= 256),
    license_code text NOT NULL CHECK (length(license_code) <= 256),
    license_dependencies text NOT NULL CHECK (length(license_dependencies) <= 256),
    vram_mib bigint CHECK (vram_mib >= 0),
    ram_mib bigint CHECK (ram_mib >= 0),
    state text NOT NULL CHECK (state IN ('discovered', 'installable', 'approved', 'acquiring', 'paused', 'verifying', 'installed',
        'update_available', 'incompatible', 'blocked', 'quarantined', 'retired', 'removing', 'removed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
-- the files of a model; the weights are files on disk, never rows
CREATE TABLE ai.model_artifact (
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    file_name text NOT NULL CHECK (length(file_name) BETWEEN 1 AND 255),
    format text NOT NULL CHECK (format IN ('onnx', 'safetensors', 'gguf', 'pickle', 'hdf5', 'unknown')),
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    precision text CHECK (length(precision) <= 32),
    quantization text CHECK (length(quantization) <= 32),
    PRIMARY KEY (model_id, sha256)
);
CREATE INDEX model_artifact_sha ON ai.model_artifact (sha256);
CREATE TABLE ai.model_use (
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    capability text NOT NULL CHECK (length(capability) BETWEEN 1 AND 128),
    PRIMARY KEY (model_id, capability)
);
-- the stores the user chose (no default); an unmounted root stays here and is reported unavailable
CREATE TABLE ai.model_store (
    id uuid PRIMARY KEY,
    root text NOT NULL UNIQUE CHECK (length(root) BETWEEN 1 AND 4096),
    label text NOT NULL DEFAULT '' CHECK (length(label) <= 128),
    created_at timestamptz NOT NULL DEFAULT now()
);
-- which file (by hash, one copy per hash and store) lies in which store
CREATE TABLE ai.model_placement (
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    store_id uuid NOT NULL REFERENCES ai.model_store (id) ON DELETE CASCADE,
    PRIMARY KEY (sha256, store_id)
);
"#,
        down: r#"
DROP TABLE ai.model_placement;
DROP TABLE ai.model_store;
DROP TABLE ai.model_use;
DROP TABLE ai.model_artifact;
DROP TABLE ai.model;
CREATE TABLE ai.model (
    id uuid PRIMARY KEY,
    sha256 text NOT NULL UNIQUE CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    family text NOT NULL CHECK (length(family) BETWEEN 1 AND 128),
    revision text NOT NULL CHECK (length(revision) <= 128),
    variant text NOT NULL CHECK (length(variant) <= 128),
    format text NOT NULL CHECK (length(format) BETWEEN 1 AND 64),
    source text NOT NULL CHECK (length(source) <= 1024),
    license_code text NOT NULL CHECK (length(license_code) <= 256),
    license_weights text NOT NULL CHECK (length(license_weights) <= 256),
    license_training_data text NOT NULL CHECK (length(license_training_data) <= 256),
    license_output text NOT NULL CHECK (length(license_output) <= 256),
    path text CHECK (length(path) <= 4096),
    state text NOT NULL CHECK (state IN ('known', 'downloading', 'ready', 'broken', 'removed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE ai.model_use (
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    capability text NOT NULL CHECK (length(capability) BETWEEN 1 AND 128),
    PRIMARY KEY (model_id, capability)
);
"#,
    },
    Step {
        version: 3,
        // AI-F2 (ADR-0008 F2, S3): the job's class (preview / background / final), its content-addressed
        // result key, and its AI phase with the history of every change, so that every state change of
        // an AI job is in the database. The phase is changed only through `AiStore::advance_phase`
        // (compare-and-set under a row lock).
        up: r#"
ALTER TABLE ai.job
    ADD COLUMN class text NOT NULL DEFAULT 'background' CHECK (class IN ('preview', 'background', 'final')),
    ADD COLUMN cache_key text CHECK (cache_key ~ '^[0-9a-f]{64}$'),
    ADD COLUMN phase text NOT NULL DEFAULT 'pending'
        CHECK (phase IN ('pending', 'preparing_model', 'loading', 'running', 'finishing', 'succeeded', 'failed', 'cancelled')),
    ADD COLUMN attempts integer NOT NULL DEFAULT 1 CHECK (attempts BETWEEN 1 AND 64),
    ADD COLUMN failure text CHECK (failure IN ('worker_crash', 'out_of_memory', 'timeout', 'model_integrity', 'license_missing',
        'security_rejected', 'invalid_request', 'database_unavailable')),
    ADD CONSTRAINT job_failure_only_when_failed CHECK ((phase = 'failed') = (failure IS NOT NULL));
CREATE TABLE ai.job_phase (
    job_id uuid NOT NULL REFERENCES ai.job (id) ON DELETE CASCADE,
    seq integer NOT NULL CHECK (seq BETWEEN 1 AND 4096),
    from_phase text NOT NULL,
    to_phase text NOT NULL,
    failure text,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (job_id, seq)
);
"#,
        down: r#"
DROP TABLE ai.job_phase;
ALTER TABLE ai.job
    DROP CONSTRAINT job_failure_only_when_failed,
    DROP COLUMN failure,
    DROP COLUMN attempts,
    DROP COLUMN phase,
    DROP COLUMN cache_key,
    DROP COLUMN class;
"#,
    },
    Step {
        version: 4,
        // CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 E3 (plan 1.4, 6c.2 and 6e): the model catalogue of a provider
        // (metadata only). A catalogue entry has no file and no hash of a file, so it is not an
        // `ai.model` row; `ai.model`, its artifacts and the stores stay as they are. The user imports a
        // snapshot (`AiStore::put_catalog`), which replaces the provider's entries in one transaction.
        // Values the source does not state are NULL ("unknown"), never a guess; what the source claims
        // (`asserted`, licence, context size) is kept apart from anything CFA4 measures.
        up: r#"
CREATE TABLE ai.provider_catalog (
    provider text PRIMARY KEY CHECK (provider ~ '^[a-z][a-z0-9_]{0,63}$'),
    enabled boolean NOT NULL DEFAULT false,
    snapshot_sha256 text CHECK (snapshot_sha256 ~ '^[0-9a-f]{64}$'),
    generated_at bigint,
    imported_at bigint,
    entry_count integer NOT NULL DEFAULT 0 CHECK (entry_count >= 0)
);
CREATE TABLE ai.provider_entry (
    provider text NOT NULL REFERENCES ai.provider_catalog (provider) ON DELETE CASCADE,
    upstream_id text NOT NULL CHECK (length(upstream_id) BETWEEN 1 AND 128),
    -- '' = the source gives no version (unknown)
    version text NOT NULL DEFAULT '' CHECK (length(version) <= 128),
    display_name text NOT NULL CHECK (length(display_name) BETWEEN 1 AND 128),
    doc_url text CHECK (length(doc_url) <= 2048),
    modalities text[] NOT NULL DEFAULT '{}',
    tasks text[] NOT NULL DEFAULT '{}',
    languages text[],
    context_tokens bigint CHECK (context_tokens >= 0),
    license_id text CHECK (length(license_id) <= 256),
    license_terms_url text CHECK (length(license_terms_url) <= 2048),
    asserted jsonb NOT NULL DEFAULT '{}',
    checked_at bigint NOT NULL,
    source_sha256 text NOT NULL CHECK (source_sha256 ~ '^[0-9a-f]{64}$'),
    PRIMARY KEY (provider, upstream_id, version)
);
CREATE INDEX provider_entry_tasks ON ai.provider_entry USING gin (tasks);
"#,
        down: r#"
DROP TABLE ai.provider_entry;
DROP TABLE ai.provider_catalog;
"#,
    },
    Step {
        version: 5,
        // CFA4-AI-JOBS-001 WP7: what an AI job run leaves behind, one row per finished step and one per
        // audit event (AC-03, AC-06, AC-13). Both are keyed by the task and the step number or the
        // event `seq`, and written with `ON CONFLICT DO NOTHING`, so a step that is journalled twice
        // after a restart leaves exactly one row. The audit chain is stored as it was made (`hash`,
        // `prev_hash`), so it can be replayed and checked from the database alone.
        up: r#"
CREATE TABLE ai.job_step (
    task_id text NOT NULL REFERENCES ai.job (task_id) ON DELETE CASCADE,
    number bigint NOT NULL CHECK (number >= 1),
    doc jsonb NOT NULL,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, number)
);
CREATE TABLE ai.job_audit (
    task_id text NOT NULL REFERENCES ai.job (task_id) ON DELETE CASCADE,
    seq bigint NOT NULL CHECK (seq >= 0),
    hash text NOT NULL CHECK (hash ~ '^[0-9a-f]{64}$'),
    prev_hash text NOT NULL CHECK (length(prev_hash) <= 64),
    doc jsonb NOT NULL,
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, seq)
);
"#,
        down: r#"
DROP TABLE ai.job_audit;
DROP TABLE ai.job_step;
"#,
    },
    Step {
        version: 6,
        // MM (plan §12.3): the model manager knows `ggml` weights (whisper.cpp), the v2 check did not.
        up: r#"
ALTER TABLE ai.model_artifact DROP CONSTRAINT model_artifact_format_check;
ALTER TABLE ai.model_artifact ADD CONSTRAINT model_artifact_format_check
    CHECK (format IN ('onnx', 'safetensors', 'gguf', 'ggml', 'pickle', 'hdf5', 'unknown'));
"#,
        down: r#"
UPDATE ai.model_artifact SET format = 'unknown' WHERE format = 'ggml';
ALTER TABLE ai.model_artifact DROP CONSTRAINT model_artifact_format_check;
ALTER TABLE ai.model_artifact ADD CONSTRAINT model_artifact_format_check
    CHECK (format IN ('onnx', 'safetensors', 'gguf', 'pickle', 'hdf5', 'unknown'));
"#,
    },
    Step {
        version: 7,
        // CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 F2-a (plan 1.6, 6g): (1) several revisions of a model are
        // several rows: `model_key` becomes `<ModelId>@<revision>` (the id never holds `@`; a row with
        // an empty revision keeps its key), so a new revision no longer overwrites the old one;
        // (2) `ai.verification`: what a check found, with what the source claimed kept apart from what
        // CFA4 measured; (3) `ai.model_event`: the state history, append-only (no UPDATE or DELETE,
        // and it has no foreign key, so the history outlives a removed model); (4) the link of a
        // catalogue entry to a model: set only by a user action, it carries no URL and no hash, and it
        // has no foreign key to the catalogue, so a catalogue refresh does not drop it.
        up: r#"
ALTER TABLE ai.model DROP CONSTRAINT model_model_key_check;
ALTER TABLE ai.model ADD CONSTRAINT model_model_key_check CHECK (length(model_key) BETWEEN 1 AND 257);
UPDATE ai.model SET model_key = model_key || '@' || revision WHERE revision <> '' AND position('@' IN model_key) = 0;
CREATE TABLE ai.verification (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    sha256 text CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    kind text NOT NULL CHECK (kind IN ('hash', 'format', 'manifest', 'license', 'compatibility')),
    result text NOT NULL CHECK (result IN ('pass', 'fail', 'unknown')),
    -- what the source states (NULL = it states nothing) and what CFA4 measured (NULL = not measured)
    claimed text CHECK (length(claimed) <= 1024),
    measured text CHECK (length(measured) <= 1024),
    detail text NOT NULL DEFAULT '' CHECK (length(detail) <= 1024),
    checked_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX verification_model ON ai.verification (model_id);
CREATE TABLE ai.model_event (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    model_key text NOT NULL CHECK (length(model_key) BETWEEN 1 AND 257),
    from_state text CHECK (from_state IN ('discovered', 'installable', 'approved', 'acquiring', 'paused', 'verifying', 'installed',
        'update_available', 'incompatible', 'blocked', 'quarantined', 'retired', 'removing', 'removed')),
    to_state text NOT NULL CHECK (to_state IN ('discovered', 'installable', 'approved', 'acquiring', 'paused', 'verifying', 'installed',
        'update_available', 'incompatible', 'blocked', 'quarantined', 'retired', 'removing', 'removed')),
    reason text NOT NULL DEFAULT '' CHECK (length(reason) <= 256),
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX model_event_key ON ai.model_event (model_key, id);
CREATE FUNCTION ai.model_event_append_only() RETURNS trigger LANGUAGE plpgsql AS
    $$ BEGIN RAISE EXCEPTION 'ai.model_event is append-only'; END $$;
CREATE TRIGGER model_event_append_only BEFORE UPDATE OR DELETE ON ai.model_event
    FOR EACH ROW EXECUTE FUNCTION ai.model_event_append_only();
CREATE TABLE ai.provider_entry_model (
    provider text NOT NULL CHECK (provider ~ '^[a-z][a-z0-9_]{0,63}$'),
    upstream_id text NOT NULL CHECK (length(upstream_id) BETWEEN 1 AND 128),
    version text NOT NULL DEFAULT '' CHECK (length(version) <= 128),
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    linked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, upstream_id, version)
);
CREATE INDEX provider_entry_model_model ON ai.provider_entry_model (model_id);
"#,
        // Fails (and so rolls back) when two revisions of one model exist: the old key shape cannot hold both.
        down: r#"
DROP TABLE ai.provider_entry_model;
DROP TABLE ai.model_event;
DROP FUNCTION ai.model_event_append_only();
DROP TABLE ai.verification;
UPDATE ai.model SET model_key = split_part(model_key, '@', 1) WHERE revision <> '' AND position('@' IN model_key) > 0;
ALTER TABLE ai.model DROP CONSTRAINT model_model_key_check;
ALTER TABLE ai.model ADD CONSTRAINT model_model_key_check CHECK (length(model_key) BETWEEN 1 AND 128);
"#,
    },
    Step {
        version: 8,
        // CFA4-MODEL-RUNTIME-MANAGER-001 MR-01 (plan 1.1 §4, decision N1, NAI-1 Backend Registry):
        // the one registry of AI runtime providers. `ai.provider_*` stays the NVIDIA Build catalogue
        // (metadata of models); this table is about the programs that run the models. A provider
        // is stored here (`runtime_registry`, `runtime_versions`, `runtime_adapters` and
        // `runtime_capabilities` of the plan in one row); a status becomes `validated` only with
        // evidence in a later table. Values the source does not state are NULL or empty
        // ("unknown"), never a guess. No foreign key leaves the schema.
        up: r#"
CREATE TABLE ai.runtime_provider (
    provider_id text PRIMARY KEY CHECK (provider_id ~ '^[a-z][a-z0-9_-]{0,63}$'),
    display_name text NOT NULL CHECK (length(display_name) BETWEEN 1 AND 128),
    kind text NOT NULL CHECK (length(kind) BETWEEN 1 AND 64),
    crate_name text CHECK (length(crate_name) <= 128),
    -- `binary` is a keyword in PostgreSQL: the column has a longer name, the field stays `binary`
    binary_path text CHECK (length(binary_path) <= 4096),
    process_command text CHECK (length(process_command) <= 2048),
    -- '' = the version is unknown
    version text NOT NULL DEFAULT '' CHECK (length(version) <= 128),
    manifest_sha256 text CHECK (manifest_sha256 ~ '^[0-9a-f]{64}$'),
    tasks text[] NOT NULL DEFAULT '{}',
    formats text[] NOT NULL DEFAULT '{}',
    devices text[] NOT NULL DEFAULT '{}',
    license_id text CHECK (length(license_id) <= 256),
    limitations text NOT NULL DEFAULT '' CHECK (length(limitations) <= 1024),
    status text NOT NULL DEFAULT 'discovered'
        CHECK (status IN ('discovered', 'validation_pending', 'validated', 'experimental', 'hold', 'disabled')),
    enabled boolean NOT NULL DEFAULT false,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX runtime_provider_enabled ON ai.runtime_provider (status, enabled);
"#,
        down: "DROP TABLE ai.runtime_provider;",
    },
    Step {
        version: 9,
        // CFA4-AMPERITE-INTEGRATION-001 F2 (plan §2.4, §12): the Capability and Technology Registry in
        // the existing `ai` schema (no second registry, no second database engine). A manifest is one
        // concrete technology version (optionally one concrete build); validation evidence is bound to
        // technology version/build/device/driver/runtime/model; the compatibility matrix stores the
        // derived per-context cell. Values are bounded and enumerated here as well as in `AiStore`:
        // every input is hostile. The registry never downloads or installs anything.
        up: r#"
CREATE TABLE ai.technology_manifest (
    technology_id text NOT NULL CHECK (length(technology_id) BETWEEN 1 AND 128),
    technology_version text NOT NULL CHECK (length(technology_version) BETWEEN 1 AND 64),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    build_id text CHECK (build_id IS NULL OR length(build_id) BETWEEN 1 AND 128),
    backend_kind text NOT NULL CHECK (backend_kind IN ('cpu', 'cuda', 'vulkan', 'rocm', 'metal', 'other')),
    backend_other_name text CHECK (backend_other_name IS NULL OR length(backend_other_name) BETWEEN 1 AND 128),
    supported_architectures jsonb NOT NULL DEFAULT '[]'::jsonb CHECK (jsonb_typeof(supported_architectures) = 'array'),
    supported_model_formats text[] NOT NULL DEFAULT '{}',
    supported_tasks text[] NOT NULL DEFAULT '{}',
    supported_features text[] NOT NULL DEFAULT '{}',
    supported_precisions text[] NOT NULL DEFAULT '{}',
    min_driver_version text CHECK (min_driver_version IS NULL OR length(min_driver_version) BETWEEN 1 AND 64),
    min_runtime_version text CHECK (min_runtime_version IS NULL OR length(min_runtime_version) BETWEEN 1 AND 64),
    supported_driver_access_modes text[] NOT NULL DEFAULT '{}',
    license text CHECK (license IS NULL OR length(license) BETWEEN 1 AND 256),
    component_role text NOT NULL DEFAULT 'engine' CHECK (component_role IN ('engine', 'library', 'cache_policy', 'reference')),
    blocker_kind text CHECK (blocker_kind IS NULL OR blocker_kind IN ('license', 'security', 'safety')),
    blocker_reason text CHECK (blocker_reason IS NULL OR length(blocker_reason) BETWEEN 1 AND 1024),
    blocker_evidence text[] NOT NULL DEFAULT '{}',
    known_limitations text[] NOT NULL DEFAULT '{}',
    project_url text NOT NULL CHECK (length(project_url) BETWEEN 1 AND 2048),
    attribution text NOT NULL CHECK (length(attribution) BETWEEN 1 AND 2048),
    source_commit text CHECK (source_commit IS NULL OR length(source_commit) BETWEEN 1 AND 128),
    source_tag text CHECK (source_tag IS NULL OR length(source_tag) BETWEEN 1 AND 128),
    integration_mode text NOT NULL CHECK (integration_mode IN ('native_library', 'separate_process', 'adapter', 'research_reference')),
    security_status text NOT NULL CHECK (security_status IN ('unknown', 'reviewed', 'blocked')),
    maintenance_status text NOT NULL CHECK (maintenance_status IN ('active', 'maintenance', 'archived', 'unknown')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (technology_id, technology_version),
    CHECK ((backend_kind = 'other') = (backend_other_name IS NOT NULL)),
    CHECK ((blocker_kind IS NULL) = (blocker_reason IS NULL)),
    CHECK (blocker_evidence = '{}' OR blocker_kind IS NOT NULL),
    CHECK (security_status <> 'blocked' OR blocker_kind IS NOT NULL)
);
CREATE TABLE ai.technology_dependency (
    technology_id text NOT NULL,
    technology_version text NOT NULL,
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    version text CHECK (version IS NULL OR length(version) BETWEEN 1 AND 128),
    license text CHECK (license IS NULL OR length(license) BETWEEN 1 AND 256),
    source_url text CHECK (source_url IS NULL OR length(source_url) BETWEEN 1 AND 2048),
    PRIMARY KEY (technology_id, technology_version, name),
    FOREIGN KEY (technology_id, technology_version)
        REFERENCES ai.technology_manifest (technology_id, technology_version) ON DELETE CASCADE
);
CREATE TABLE ai.validation_evidence (
    id bigserial PRIMARY KEY,
    technology_id text NOT NULL,
    technology_version text NOT NULL,
    build_id text CHECK (build_id IS NULL OR length(build_id) BETWEEN 1 AND 128),
    device_id text CHECK (device_id IS NULL OR length(device_id) BETWEEN 1 AND 256),
    driver_version text CHECK (driver_version IS NULL OR length(driver_version) BETWEEN 1 AND 64),
    runtime_version text CHECK (runtime_version IS NULL OR length(runtime_version) BETWEEN 1 AND 64),
    model_id text CHECK (model_id IS NULL OR length(model_id) BETWEEN 1 AND 128),
    quantization text CHECK (quantization IS NULL OR length(quantization) BETWEEN 1 AND 64),
    level text NOT NULL CHECK (level IN ('l0_metadata', 'l1_build', 'l2_device_smoke', 'l3_functional',
        'l4_quality', 'l5_performance', 'l6_stability')),
    status text NOT NULL CHECK (status IN ('discovered', 'license_reviewed', 'source_reviewed', 'build_validated',
        'device_validated', 'function_validated', 'quality_validated', 'performance_validated',
        'stability_validated', 'approved_for_auto_selection', 'blocked')),
    verified_at_ms bigint CHECK (verified_at_ms IS NULL OR verified_at_ms >= 0),
    notes text[] NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (technology_id, technology_version)
        REFERENCES ai.technology_manifest (technology_id, technology_version) ON DELETE CASCADE
);
CREATE UNIQUE INDEX validation_evidence_exact ON ai.validation_evidence (
    technology_id, technology_version, COALESCE(build_id, ''), COALESCE(device_id, ''), COALESCE(driver_version, ''),
    COALESCE(runtime_version, ''), COALESCE(model_id, ''), COALESCE(quantization, ''), level, status
);
CREATE TABLE ai.compatibility_matrix (
    technology_id text NOT NULL,
    technology_version text NOT NULL,
    build_id text CHECK (build_id IS NULL OR length(build_id) BETWEEN 1 AND 128),
    device_id text NOT NULL CHECK (length(device_id) BETWEEN 1 AND 256),
    driver_version text CHECK (driver_version IS NULL OR length(driver_version) BETWEEN 1 AND 64),
    runtime_version text CHECK (runtime_version IS NULL OR length(runtime_version) BETWEEN 1 AND 64),
    model_id text CHECK (model_id IS NULL OR length(model_id) BETWEEN 1 AND 128),
    quantization text CHECK (quantization IS NULL OR length(quantization) BETWEEN 1 AND 64),
    status text NOT NULL CHECK (status IN ('discovered', 'license_reviewed', 'source_reviewed', 'build_validated',
        'device_validated', 'function_validated', 'quality_validated', 'performance_validated',
        'stability_validated', 'approved_for_auto_selection', 'blocked')),
    validation_level text CHECK (validation_level IS NULL OR validation_level IN ('l0_metadata', 'l1_build', 'l2_device_smoke',
        'l3_functional', 'l4_quality', 'l5_performance', 'l6_stability')),
    approved_for_auto_selection boolean NOT NULL DEFAULT false,
    matched_evidence jsonb,
    reason text NOT NULL DEFAULT '' CHECK (length(reason) <= 1024),
    updated_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (technology_id, technology_version)
        REFERENCES ai.technology_manifest (technology_id, technology_version) ON DELETE CASCADE,
    CHECK ((status = 'approved_for_auto_selection') = approved_for_auto_selection)
);
CREATE UNIQUE INDEX compatibility_matrix_cell ON ai.compatibility_matrix (
    technology_id, technology_version, COALESCE(build_id, ''), device_id, COALESCE(driver_version, ''),
    COALESCE(runtime_version, ''), COALESCE(model_id, ''), COALESCE(quantization, '')
);
"#,
        down: r#"
DROP TABLE ai.compatibility_matrix;
DROP TABLE ai.validation_evidence;
DROP TABLE ai.technology_dependency;
DROP TABLE ai.technology_manifest;
"#,
    },
    Step {
        // 9 is reserved for the F2 registry tables (CFA4-MODEL-RUNTIME-MANAGER-001 2.3, 1A): F2 is
        // merged first; the ledger applies by the highest applied version, so F3 keeps 10.
        version: 10,
        // CFA4-AMPERITE-INTEGRATION-001 FINAL 3.4 F3 (D9): immutable, versioned AHTO execution
        // plans and the decision log. Both are append-only: no UPDATE and no DELETE (a historical
        // decision can never be rewritten); a new plan revision is a new (plan_id, plan_version)
        // row. The decision record holds the structured inputs, chosen backend, rejected
        // candidates, rationale and decision time; the plan row holds the full ExecutionPlan.
        up: r#"
CREATE TABLE ai.execution_plan (
    plan_id text NOT NULL CHECK (length(plan_id) BETWEEN 1 AND 256),
    plan_version integer NOT NULL CHECK (plan_version >= 1),
    schema_version integer NOT NULL CHECK (schema_version >= 1),
    plan jsonb NOT NULL CHECK (pg_column_size(plan) <= 262144),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (plan_id, plan_version)
);
CREATE INDEX execution_plan_recorded ON ai.execution_plan (recorded_at DESC, plan_id, plan_version DESC);
CREATE FUNCTION ai.execution_plan_append_only() RETURNS trigger LANGUAGE plpgsql AS
    $$ BEGIN RAISE EXCEPTION 'ai.execution_plan is append-only'; END $$;
CREATE TRIGGER execution_plan_append_only BEFORE UPDATE OR DELETE ON ai.execution_plan
    FOR EACH ROW EXECUTE FUNCTION ai.execution_plan_append_only();
CREATE TABLE ai.decision_record (
    decision_id text PRIMARY KEY CHECK (length(decision_id) BETWEEN 1 AND 256),
    plan_id text NOT NULL CHECK (length(plan_id) BETWEEN 1 AND 256),
    chosen_backend text NOT NULL CHECK (length(chosen_backend) BETWEEN 1 AND 256),
    record jsonb NOT NULL CHECK (pg_column_size(record) <= 262144),
    decided_at_ms bigint NOT NULL CHECK (decided_at_ms >= 0),
    recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX decision_record_plan ON ai.decision_record (plan_id, decided_at_ms, decision_id);
CREATE FUNCTION ai.decision_record_append_only() RETURNS trigger LANGUAGE plpgsql AS
    $$ BEGIN RAISE EXCEPTION 'ai.decision_record is append-only'; END $$;
CREATE TRIGGER decision_record_append_only BEFORE UPDATE OR DELETE ON ai.decision_record
    FOR EACH ROW EXECUTE FUNCTION ai.decision_record_append_only();
"#,
        down: r#"
DROP TABLE ai.decision_record;
DROP FUNCTION ai.decision_record_append_only();
DROP TABLE ai.execution_plan;
DROP FUNCTION ai.execution_plan_append_only();
"#,
    },
    Step {
        version: 11,
        // CFA4-MODEL-RUNTIME-MANAGER-001 2.3, MR-17 (plan §4 2.0 addition, §11): the index of the shared engine cache.
        // The compiled binaries stay in the file system (`~/.cache/cfa4/ai-engines/<vendor>/<key>/`), never in the
        // database. One row per key (the SHA-256 of the canonical compile inputs); a row is `invalid` when the file failed
        // its check and is never loaded again. No foreign key: the model may leave the registry while the file stays.
        up: r#"
CREATE TABLE ai.engine_cache (
    key_sha256 text PRIMARY KEY CHECK (key_sha256 ~ '^[0-9a-f]{64}$'),
    model_id text NOT NULL CHECK (length(model_id) BETWEEN 1 AND 256),
    provider_id text NOT NULL CHECK (provider_id ~ '^[a-z][a-z0-9_-]{0,63}$'),
    device_arch text NOT NULL CHECK (length(device_arch) BETWEEN 1 AND 128),
    runtime_version text NOT NULL CHECK (length(runtime_version) BETWEEN 1 AND 128),
    compiler_version text NOT NULL CHECK (length(compiler_version) BETWEEN 1 AND 128),
    driver_version text NOT NULL DEFAULT '' CHECK (length(driver_version) <= 128),
    precision text NOT NULL CHECK (length(precision) BETWEEN 1 AND 32),
    profile text NOT NULL CHECK (length(profile) BETWEEN 1 AND 64),
    artifact_path text NOT NULL CHECK (length(artifact_path) BETWEEN 1 AND 4096),
    artifact_sha256 text NOT NULL CHECK (artifact_sha256 ~ '^[0-9a-f]{64}$'),
    size_bytes bigint NOT NULL CHECK (size_bytes >= 0),
    compile_ms bigint NOT NULL CHECK (compile_ms >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz NOT NULL DEFAULT now(),
    state text NOT NULL DEFAULT 'ready' CHECK (state IN ('ready', 'invalid'))
);
CREATE INDEX engine_cache_last_used ON ai.engine_cache (last_used_at);
"#,
        down: "DROP TABLE ai.engine_cache;",
    },
    Step {
        version: 12,
        // CFA4-DONOR-UPSTASH-WORKFLOW-001 8.4 (G1): what came of a decision and how it was judged.
        // Both are append-only. An unknown measurement is NULL.
        up: r#"
CREATE TABLE ai.decision_outcome (
    decision_id text NOT NULL REFERENCES ai.decision_record (decision_id),
    attempt integer NOT NULL CHECK (attempt >= 1),
    status text NOT NULL CHECK (status IN ('succeeded', 'failed', 'cancelled')),
    failure_class text CHECK (length(failure_class) BETWEEN 1 AND 256),
    device text CHECK (length(device) BETWEEN 1 AND 256),
    peak_vram_bytes bigint CHECK (peak_vram_bytes >= 0),
    peak_ram_bytes bigint CHECK (peak_ram_bytes >= 0),
    run_ms bigint CHECK (run_ms >= 0),
    load_ms bigint CHECK (load_ms >= 0),
    energy_mj bigint CHECK (energy_mj >= 0),
    estimated_vram_bytes bigint CHECK (estimated_vram_bytes >= 0),
    fallback text CHECK (length(fallback) BETWEEN 1 AND 4096),
    report_ref text CHECK (length(report_ref) BETWEEN 1 AND 4096),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (decision_id, attempt),
    CHECK ((status = 'failed') = (failure_class IS NOT NULL))
);
CREATE FUNCTION ai.decision_outcome_append_only() RETURNS trigger LANGUAGE plpgsql AS
    $$ BEGIN RAISE EXCEPTION 'ai.decision_outcome is append-only'; END $$;
CREATE TRIGGER decision_outcome_append_only BEFORE UPDATE OR DELETE ON ai.decision_outcome
    FOR EACH ROW EXECUTE FUNCTION ai.decision_outcome_append_only();
CREATE TABLE ai.decision_review (
    review_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    decision_id text NOT NULL REFERENCES ai.decision_record (decision_id),
    verdict text NOT NULL CHECK (verdict IN ('validated', 'rejected')),
    reviewer_kind text NOT NULL CHECK (reviewer_kind IN ('human', 'check')),
    reviewed_by text NOT NULL CHECK (length(reviewed_by) BETWEEN 1 AND 256),
    reason text NOT NULL CHECK (length(reason) BETWEEN 1 AND 4096),
    reviewed_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX decision_review_decision ON ai.decision_review (decision_id, review_id);
CREATE FUNCTION ai.decision_review_append_only() RETURNS trigger LANGUAGE plpgsql AS
    $$ BEGIN RAISE EXCEPTION 'ai.decision_review is append-only'; END $$;
CREATE TRIGGER decision_review_append_only BEFORE UPDATE OR DELETE ON ai.decision_review
    FOR EACH ROW EXECUTE FUNCTION ai.decision_review_append_only();
"#,
        down: r#"
DROP TABLE ai.decision_review;
DROP FUNCTION ai.decision_review_append_only();
DROP TABLE ai.decision_outcome;
DROP FUNCTION ai.decision_outcome_append_only();
"#,
    },
    Step {
        version: 13,
        // CFA4-MODEL-MANAGER-001 1.5 15.3/I (ST-3): a model of several files. An artifact is one file by its
        // relative path (two folders may hold identical bytes), with its role, shard number and what the
        // inspection read. `ai.verification.verdict` is the verdict of 14.1. `ai.model_lineage` keeps what a
        // model was made from; it names the parent by key, without a foreign key, so it outlives the parent.
        up: r#"
ALTER TABLE ai.model_artifact
    ADD COLUMN role text CHECK (role IN ('weights', 'index', 'config', 'tokenizer', 'adapter', 'other_data')),
    ADD COLUMN shard_no integer CHECK (shard_no >= 0),
    ADD COLUMN inspection jsonb CHECK (octet_length(inspection::text) <= 65536),
    DROP CONSTRAINT model_artifact_pkey,
    ADD PRIMARY KEY (model_id, file_name);
ALTER TABLE ai.verification
    ADD COLUMN verdict text CHECK (verdict IN ('clean', 'suspicious', 'incomplete', 'malicious', 'error'));
CREATE TABLE ai.model_lineage (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    model_id uuid NOT NULL REFERENCES ai.model (id) ON DELETE CASCADE,
    parent_key text NOT NULL CHECK (length(parent_key) BETWEEN 1 AND 257),
    parent_package text CHECK (parent_package ~ '^[0-9a-f]{64}$'),
    relation text NOT NULL CHECK (relation IN ('adapter_of', 'converted_from', 'merged_from', 'quantized_from')),
    tool text NOT NULL DEFAULT '' CHECK (length(tool) <= 128),
    tool_version text NOT NULL DEFAULT '' CHECK (length(tool_version) <= 128),
    params jsonb NOT NULL DEFAULT '{}' CHECK (octet_length(params::text) <= 65536),
    at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (model_id, parent_key, relation)
);
"#,
        // Fails (and so rolls back) when a model holds two files with the same hash: the old key cannot hold both.
        down: r#"
ALTER TABLE ai.model_artifact
    DROP CONSTRAINT model_artifact_pkey,
    ADD PRIMARY KEY (model_id, sha256);
DROP TABLE ai.model_lineage;
ALTER TABLE ai.verification DROP COLUMN verdict;
ALTER TABLE ai.model_artifact DROP COLUMN role, DROP COLUMN shard_no, DROP COLUMN inspection;
"#,
    },
    Step {
        version: 14,
        // CFA4-LOCALLY-UNCENSORED-ADAPTATION-001 LU-1 (4.1): the claimed refusal behaviour of a
        // model. NULL = the source says nothing (shown as unknown).
        up: r#"
ALTER TABLE ai.model ADD COLUMN behaviour text CHECK (behaviour IN ('unknown', 'standard', 'low_restriction', 'refusal_modified'));
ALTER TABLE ai.model ADD COLUMN behaviour_source text CHECK (behaviour_source IN ('publisher', 'user'));
ALTER TABLE ai.model ADD COLUMN base_model text CHECK (length(base_model) BETWEEN 1 AND 128);
"#,
        down: r#"
ALTER TABLE ai.model DROP COLUMN behaviour, DROP COLUMN behaviour_source, DROP COLUMN base_model;
"#,
    },
    Step {
        version: 15,
        // CFA4-DONOR-UPSTASH-WORKFLOW-001 8.3, G2: experience is a view over the decisions, not a second
        // store. A proposed rule and every decision about it are append-only rows; only a person decides.
        up: r#"
CREATE VIEW ai.decision_experience AS
SELECT d.record->'inputs'->>'device_fingerprint' AS device_fingerprint,
       d.record->'inputs'->>'driver_version' AS driver_version,
       d.record->'inputs'->>'technology' AS technology,
       d.record->'inputs'->>'model_hash' AS model_hash,
       d.record->'inputs'->>'precision' AS precision,
       count(*) AS runs,
       count(*) FILTER (WHERE o.status = 'succeeded') AS succeeded,
       count(*) FILTER (WHERE o.status = 'failed') AS failed,
       coalesce(array_agg(DISTINCT o.failure_class) FILTER (WHERE o.failure_class IS NOT NULL), '{}') AS failure_classes,
       max(o.peak_vram_bytes) AS max_peak_vram_bytes,
       avg(o.run_ms)::bigint AS mean_run_ms,
       avg(o.peak_vram_bytes - o.estimated_vram_bytes)::bigint AS mean_vram_estimate_gap_bytes,
       (array_agg(d.decision_id ORDER BY o.recorded_at DESC, d.decision_id, o.attempt))[1:32] AS decision_ids
FROM ai.decision_record d JOIN ai.decision_outcome o ON o.decision_id = d.decision_id
WHERE d.record->'inputs' ? 'device_fingerprint'
GROUP BY 1, 2, 3, 4, 5;
CREATE TABLE ai.policy_candidate (
    candidate_id text PRIMARY KEY CHECK (length(candidate_id) BETWEEN 1 AND 256),
    content jsonb NOT NULL CHECK (octet_length(content::text) <= 4096),
    evidence text[] NOT NULL CHECK (cardinality(evidence) BETWEEN 1 AND 32),
    proposed_by text NOT NULL CHECK (length(proposed_by) BETWEEN 1 AND 256),
    proposed_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE ai.policy_event (
    event_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    candidate_id text NOT NULL REFERENCES ai.policy_candidate (candidate_id),
    state text NOT NULL CHECK (state IN ('approved', 'rejected', 'revoked')),
    decided_by text NOT NULL CHECK (length(decided_by) BETWEEN 1 AND 256),
    reason text NOT NULL CHECK (length(reason) BETWEEN 1 AND 4096),
    policy_version text NOT NULL CHECK (length(policy_version) BETWEEN 1 AND 256),
    decided_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX policy_event_verdict ON ai.policy_event (candidate_id) WHERE state IN ('approved', 'rejected');
CREATE UNIQUE INDEX policy_event_revocation ON ai.policy_event (candidate_id) WHERE state = 'revoked';
CREATE FUNCTION ai.policy_append_only() RETURNS trigger LANGUAGE plpgsql AS
    $$ BEGIN RAISE EXCEPTION '% is append-only', TG_TABLE_NAME; END $$;
CREATE TRIGGER policy_candidate_append_only BEFORE UPDATE OR DELETE ON ai.policy_candidate
    FOR EACH ROW EXECUTE FUNCTION ai.policy_append_only();
CREATE TRIGGER policy_event_append_only BEFORE UPDATE OR DELETE ON ai.policy_event
    FOR EACH ROW EXECUTE FUNCTION ai.policy_append_only();
"#,
        down: r#"
DROP TABLE ai.policy_event;
DROP TABLE ai.policy_candidate;
DROP FUNCTION ai.policy_append_only();
DROP VIEW ai.decision_experience;
"#,
    },
    Step {
        version: 16,
        // CFA4-AG-UI-INTEGRATION-001 F6 (ADR 0027): what the user allowed to be sent where, and what
        // was used. A consent is never deleted by the code, only revoked. No key and no text here.
        up: r#"
CREATE TABLE ai.provider_consent (
    consent_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    project_uuid uuid NOT NULL,
    endpoint text NOT NULL CHECK (length(endpoint) BETWEEN 1 AND 512),
    destination text NOT NULL CHECK (length(destination) BETWEEN 1 AND 512),
    data text NOT NULL CHECK (data IN ('user_text', 'project_text')),
    granted_by text NOT NULL CHECK (length(granted_by) BETWEEN 1 AND 256),
    granted_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz
);
CREATE UNIQUE INDEX provider_consent_in_force ON ai.provider_consent (project_uuid, endpoint, destination, data) WHERE revoked_at IS NULL;
CREATE TABLE ai.provider_usage_record (
    usage_id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    project_uuid uuid,
    endpoint text NOT NULL CHECK (length(endpoint) BETWEEN 1 AND 512),
    model text NOT NULL CHECK (length(model) BETWEEN 1 AND 512),
    outcome text NOT NULL CHECK (outcome IN ('done', 'failed', 'cancelled')),
    input_tokens bigint CHECK (input_tokens >= 0),
    output_tokens bigint CHECK (output_tokens >= 0),
    estimated_cost_micros bigint CHECK (estimated_cost_micros >= 0),
    recorded_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX provider_usage_project ON ai.provider_usage_record (project_uuid, recorded_at);
"#,
        down: r#"
DROP TABLE ai.provider_usage_record;
DROP TABLE ai.provider_consent;
"#,
    },
    Step {
        version: 17,
        // CFA4-AUDIO-LAYER-MASTER-PLAN-001 7.2, F3 (ADR 0025): voice profiles and the consent they
        // stand on, where a generated or processed audio file came from, captured speech and
        // constructed languages. A TTS / ASR / VAD job stays one `ai.job` row. Media and transcripts
        // are referred to by value (no foreign key out of `ai`).
        up: r#"
-- written only from a GUI gesture of the user (R5.12); revoked, never deleted by the code
CREATE TABLE ai.voice_consent (
    id uuid PRIMARY KEY,
    subject_label text NOT NULL CHECK (length(subject_label) BETWEEN 1 AND 256),
    basis text NOT NULL CHECK (basis IN ('self', 'written_consent', 'synthetic_only')),
    evidence_hash text CHECK (evidence_hash ~ '^[0-9a-f]{64}$'),
    approved_by_human_at timestamptz NOT NULL DEFAULT now(),
    revoked_at timestamptz,
    audit_event_hash text NOT NULL CHECK (audit_event_hash ~ '^[0-9a-f]{64}$')
);
CREATE TABLE ai.voice_profile (
    id uuid PRIMARY KEY,
    project_ref text NOT NULL CHECK (length(project_ref) BETWEEN 1 AND 4096),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 256),
    kind text NOT NULL CHECK (kind IN ('builtin', 'designed', 'cloned', 'conlang')),
    engine_id text NOT NULL CHECK (length(engine_id) BETWEEN 1 AND 128),
    model_id uuid REFERENCES ai.model (id) ON DELETE SET NULL,
    language_codes text[] NOT NULL DEFAULT '{}',
    consent_id uuid REFERENCES ai.voice_consent (id),
    is_synthetic boolean NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT voice_profile_clone_needs_consent CHECK (kind <> 'cloned' OR consent_id IS NOT NULL)
);
CREATE INDEX voice_profile_project ON ai.voice_profile (project_ref);
CREATE TABLE ai.audio_job_provenance (
    job_id uuid PRIMARY KEY REFERENCES ai.job (id) ON DELETE CASCADE,
    source_media_id text CHECK (length(source_media_id) BETWEEN 1 AND 4096),
    source_sha256 text CHECK (source_sha256 ~ '^[0-9a-f]{64}$'),
    output_media_id text CHECK (length(output_media_id) BETWEEN 1 AND 4096),
    output_sha256 text CHECK (output_sha256 ~ '^[0-9a-f]{64}$'),
    model_id uuid REFERENCES ai.model (id) ON DELETE SET NULL,
    model_version text NOT NULL CHECK (length(model_version) <= 128),
    runtime_version text NOT NULL CHECK (length(runtime_version) BETWEEN 1 AND 128),
    backend text NOT NULL CHECK (length(backend) BETWEEN 1 AND 64),
    params_json jsonb NOT NULL DEFAULT '{}',
    sample_rate integer CHECK (sample_rate BETWEEN 1 AND 768000),
    channels integer CHECK (channels BETWEEN 1 AND 64),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE ai.voice_capture (
    id uuid PRIMARY KEY,
    project_ref text NOT NULL CHECK (length(project_ref) BETWEEN 1 AND 4096),
    media_id text NOT NULL CHECK (length(media_id) BETWEEN 1 AND 4096),
    transcript_id text CHECK (length(transcript_id) BETWEEN 1 AND 256),
    language text CHECK (length(language) BETWEEN 1 AND 35),
    vad_segments_json jsonb NOT NULL DEFAULT '[]',
    speaker_segments_json jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE ai.conlang_profile (
    id uuid PRIMARY KEY,
    project_ref text NOT NULL CHECK (length(project_ref) BETWEEN 1 AND 4096),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 256),
    -- a u64
    seed numeric(20, 0) NOT NULL CHECK (seed BETWEEN 0 AND 18446744073709551615),
    phonology_json jsonb NOT NULL,
    lexicon_json jsonb NOT NULL,
    voice_profile_id uuid REFERENCES ai.voice_profile (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
"#,
        down: r#"
DROP TABLE ai.conlang_profile;
DROP TABLE ai.voice_capture;
DROP TABLE ai.audio_job_provenance;
DROP TABLE ai.voice_profile;
DROP TABLE ai.voice_consent;
"#,
    },
];

const CACHE: &[Step] = &[Step {
    version: 1,
    up: r#"
CREATE SCHEMA cache;
-- the index of the content-addressed cache; the files stay on disk
CREATE TABLE cache.entry (
    key text PRIMARY KEY CHECK (length(key) BETWEEN 1 AND 256),
    file text NOT NULL CHECK (length(file) BETWEEN 1 AND 4096),
    size_bytes bigint NOT NULL CHECK (size_bytes >= 0),
    tier text NOT NULL CHECK (tier IN ('preview', 'final')),
    last_used_at timestamptz NOT NULL DEFAULT now(),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX entry_lru ON cache.entry (last_used_at, key);
"#,
    down: "DROP SCHEMA cache CASCADE;",
}];

/// The Media Intelligence index (CFA4-MEDIA-INTELLIGENCE-001 F1, DATA-PG 4.5, F0.4). Purely derived
/// data (P9): the `.fcproj` wins, and the whole schema can be dropped and rebuilt. No foreign key
/// leaves the schema (one migration owner per schema); `model_id` and `weight_sha256` name rows of
/// `ai.model` by value. Time is `cfa4_time::Tick` as `bigint`. `mi.embedding` needs pgvector and is
/// created by a later step that tolerates a cluster without the extension.
const MI: &[Step] = &[Step {
    version: 1,
    up: r#"
CREATE SCHEMA mi;
-- one row per media file, identified by its content hash, never by its path (R1: `sha256s1`);
-- until the background indexer has computed the hash the asset is `pending_hash` and has none
CREATE TABLE mi.asset (
    id uuid PRIMARY KEY,
    hash_alg text CHECK (hash_alg IN ('sha256s1', 'sha256')),
    content_hash bytea CHECK (length(content_hash) = 32),
    last_path text CHECK (length(last_path) BETWEEN 1 AND 4096),
    duration_ticks bigint CHECK (duration_ticks >= 0),
    index_state text NOT NULL CHECK (index_state IN ('pending_hash', 'pending', 'indexing', 'indexed', 'failed')),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (hash_alg, content_hash),
    CHECK ((hash_alg IS NULL) = (content_hash IS NULL)),
    CHECK (index_state = 'pending_hash' OR content_hash IS NOT NULL)
);
-- which project files use an asset; `project_id` stays empty until the `.fcproj` has a stable id
CREATE TABLE mi.project_link (
    asset_id uuid NOT NULL REFERENCES mi.asset (id) ON DELETE CASCADE,
    project_path text NOT NULL CHECK (length(project_path) BETWEEN 1 AND 4096),
    project_id uuid,
    media_item_ref text NOT NULL CHECK (length(media_item_ref) BETWEEN 1 AND 256),
    seen_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (asset_id, project_path, media_item_ref)
);
-- a rebuild writes a new generation next to the active one and swaps them in one transaction
-- (AC-09): the old generation stays searchable until the new one is complete
CREATE TABLE mi.index_generation (
    asset_id uuid NOT NULL REFERENCES mi.asset (id) ON DELETE CASCADE,
    generation bigint NOT NULL CHECK (generation >= 1),
    state text NOT NULL CHECK (state IN ('building', 'active', 'retired')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (asset_id, generation)
);
CREATE UNIQUE INDEX index_generation_active ON mi.index_generation (asset_id) WHERE state = 'active';
CREATE TABLE mi.segment (
    id uuid PRIMARY KEY,
    asset_id uuid NOT NULL,
    generation bigint NOT NULL,
    start_tick bigint NOT NULL CHECK (start_tick >= 0),
    end_tick bigint NOT NULL,
    kind text NOT NULL CHECK (kind IN ('shot', 'scene', 'speech', 'silence', 'music')),
    provenance text NOT NULL CHECK (provenance IN ('HUMAN', 'AI_GENERATED', 'AI_TRANSFORMED', 'AI_DERIVED_HUMAN_EDITED', 'SOURCE_DERIVED', 'MACHINE_EXTRACTED', 'MIXED', 'UNKNOWN')),
    CHECK (start_tick < end_tick),
    FOREIGN KEY (asset_id, generation) REFERENCES mi.index_generation (asset_id, generation) ON DELETE CASCADE
);
CREATE INDEX segment_asset ON mi.segment (asset_id, generation, start_tick);
-- the text is derived (P8); the language-neutral `simple` configuration, because one film mixes languages
CREATE TABLE mi.transcript (
    segment_id uuid PRIMARY KEY REFERENCES mi.segment (id) ON DELETE CASCADE,
    text text NOT NULL CHECK (length(text) <= 65536),
    lang text CHECK (length(lang) BETWEEN 2 AND 35),
    speaker integer CHECK (speaker >= 0),
    speaker_name text CHECK (length(speaker_name) <= 256),
    confidence real CHECK (confidence BETWEEN 0 AND 1),
    source_rev text CHECK (length(source_rev) <= 256),
    tsv tsvector GENERATED ALWAYS AS (to_tsvector('simple', text)) STORED
);
CREATE INDEX transcript_tsv ON mi.transcript USING gin (tsv);
CREATE TABLE mi.tag (
    id bigserial PRIMARY KEY,
    segment_id uuid NOT NULL REFERENCES mi.segment (id) ON DELETE CASCADE,
    label text NOT NULL CHECK (length(label) BETWEEN 1 AND 256),
    confidence real CHECK (confidence BETWEEN 0 AND 1),
    implementation text NOT NULL CHECK (length(implementation) BETWEEN 1 AND 128),
    model_id uuid,
    provenance text NOT NULL CHECK (provenance IN ('HUMAN', 'AI_GENERATED', 'AI_TRANSFORMED', 'AI_DERIVED_HUMAN_EDITED', 'SOURCE_DERIVED', 'MACHINE_EXTRACTED', 'MIXED', 'UNKNOWN'))
);
CREATE INDEX tag_label ON mi.tag (label);
CREATE INDEX tag_segment ON mi.tag (segment_id);
-- the proof behind every machine finding (AC-08); a score is never shown as fact
CREATE TABLE mi.evidence (
    id bigserial PRIMARY KEY,
    segment_id uuid NOT NULL REFERENCES mi.segment (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (length(kind) BETWEEN 1 AND 64),
    model_id uuid,
    confidence real CHECK (confidence BETWEEN 0 AND 1),
    provenance_class text NOT NULL CHECK (provenance_class IN ('HUMAN', 'AI_GENERATED', 'AI_TRANSFORMED', 'AI_DERIVED_HUMAN_EDITED', 'SOURCE_DERIVED', 'MACHINE_EXTRACTED', 'MIXED', 'UNKNOWN')),
    review_state text NOT NULL DEFAULT 'unreviewed' CHECK (review_state IN ('unreviewed', 'confirmed', 'rejected')),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX evidence_segment ON mi.evidence (segment_id);
-- an embedding model; `vector` indexes up to 2000 dimensions, `halfvec` up to 4000 (pgvector 0.8 HNSW, P10)
CREATE TABLE mi.embedding_model (
    id uuid PRIMARY KEY,
    implementation text NOT NULL CHECK (length(implementation) BETWEEN 1 AND 128),
    weight_sha256 text NOT NULL CHECK (weight_sha256 ~ '^[0-9a-f]{64}$'),
    dims integer NOT NULL CHECK (dims >= 1),
    metric text NOT NULL CHECK (metric IN ('cosine', 'l2', 'ip')),
    storage text NOT NULL CHECK (storage IN ('vector', 'halfvec')),
    modality text NOT NULL CHECK (modality IN ('image', 'text', 'audio')),
    index_name text CHECK (length(index_name) <= 63),
    state text NOT NULL CHECK (state IN ('new', 'indexing', 'ready', 'failed')),
    CHECK ((storage = 'vector' AND dims <= 2000) OR (storage = 'halfvec' AND dims <= 4000)),
    UNIQUE (implementation, weight_sha256, modality)
);
-- face embeddings only after the person switched them on for the project
CREATE TABLE mi.face_consent (
    project_ref text PRIMARY KEY CHECK (length(project_ref) BETWEEN 1 AND 4096),
    enabled boolean NOT NULL DEFAULT false,
    enabled_at timestamptz,
    enabled_by text CHECK (length(enabled_by) <= 256),
    CHECK (NOT enabled OR (enabled_at IS NOT NULL AND enabled_by IS NOT NULL))
);
-- where an `index` task stopped: one row per finished stage; the queue's own `tasks.checkpoint`
-- stays in the `tasks` schema (one schema, one migration owner)
CREATE TABLE mi.job_checkpoint (
    task_id text NOT NULL CHECK (length(task_id) BETWEEN 1 AND 256),
    stage bigint NOT NULL CHECK (stage >= 0),
    asset_id uuid NOT NULL,
    generation bigint NOT NULL,
    detail jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (pg_column_size(detail) <= 65536),
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (task_id, stage),
    FOREIGN KEY (asset_id, generation) REFERENCES mi.index_generation (asset_id, generation) ON DELETE CASCADE
);
"#,
    down: "DROP SCHEMA mi CASCADE;",
}];

/// The training schema (CFA4-AI-MODEL-TRAINING-001 §6, gate TR-F1). Jobs, runs, parameter history,
/// checkpoints, adapters and provenance; datasets, evaluations, experiments and approvals come with
/// their own gates as later steps. Weights, checkpoints and datasets are files: the rows keep the
/// path, the SHA-256 and the state only. No foreign key leaves the schema (one migration owner per
/// schema): `task_id` names a `tasks.task` row and `base_model_sha256` an `ai.model` row by value.
/// A checkpoint is valid only after its atomic save was verified (`valid`).
const TRAIN: &[Step] = &[Step {
    version: 1,
    up: r#"
CREATE SCHEMA train;
CREATE TABLE train.job (
    id uuid PRIMARY KEY,
    task_id text NOT NULL UNIQUE CHECK (length(task_id) BETWEEN 1 AND 256),
    kind text NOT NULL CHECK (kind IN ('pretrain', 'sft', 'lora', 'preference', 'rl', 'evaluation')),
    title text NOT NULL CHECK (length(title) BETWEEN 1 AND 256),
    base_model_sha256 text CHECK (base_model_sha256 ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
-- the original parameters and every adjusted variant, with the reason (no silent change)
CREATE TABLE train.config (
    id uuid PRIMARY KEY,
    job_id uuid NOT NULL REFERENCES train.job (id) ON DELETE CASCADE,
    seq integer NOT NULL CHECK (seq >= 0),
    variant text NOT NULL CHECK (variant IN ('original', 'adjusted')),
    params jsonb NOT NULL,
    reason text NOT NULL DEFAULT '' CHECK (length(reason) <= 4096),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (job_id, seq)
);
CREATE TABLE train.run (
    id uuid PRIMARY KEY,
    job_id uuid NOT NULL REFERENCES train.job (id) ON DELETE CASCADE,
    seq integer NOT NULL CHECK (seq >= 0),
    state text NOT NULL CHECK (state IN ('running', 'paused', 'stopped', 'completed', 'failed')),
    seed bigint NOT NULL,
    resumed_from uuid,
    last_step bigint NOT NULL DEFAULT 0 CHECK (last_step >= 0),
    detail text NOT NULL DEFAULT '' CHECK (length(detail) <= 4096),
    started_at timestamptz NOT NULL DEFAULT now(),
    ended_at timestamptz,
    UNIQUE (job_id, seq)
);
CREATE TABLE train.checkpoint (
    id uuid PRIMARY KEY,
    run_id uuid NOT NULL REFERENCES train.run (id) ON DELETE CASCADE,
    step bigint NOT NULL CHECK (step >= 0),
    path text NOT NULL CHECK (length(path) BETWEEN 1 AND 4096),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    size_bytes bigint NOT NULL CHECK (size_bytes >= 0),
    optimizer_path text CHECK (length(optimizer_path) <= 4096),
    optimizer_sha256 text CHECK (optimizer_sha256 ~ '^[0-9a-f]{64}$'),
    valid boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, step),
    CHECK ((optimizer_path IS NULL) = (optimizer_sha256 IS NULL))
);
CREATE INDEX checkpoint_valid ON train.checkpoint (run_id, step DESC) WHERE valid;
CREATE TABLE train.adapter (
    id uuid PRIMARY KEY,
    job_id uuid NOT NULL REFERENCES train.job (id) ON DELETE CASCADE,
    base_model_sha256 text NOT NULL CHECK (base_model_sha256 ~ '^[0-9a-f]{64}$'),
    version integer NOT NULL CHECK (version >= 1),
    path text NOT NULL CHECK (length(path) BETWEEN 1 AND 4096),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    config jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (job_id, version)
);
-- where the base model, dataset and tokenizer came from and under which terms: recorded and
-- shown, never a ban (D3)
CREATE TABLE train.provenance (
    id uuid PRIMARY KEY,
    job_id uuid NOT NULL REFERENCES train.job (id) ON DELETE CASCADE,
    subject text NOT NULL CHECK (subject IN ('base_model', 'dataset', 'tokenizer')),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 256),
    source text NOT NULL DEFAULT '' CHECK (length(source) <= 1024),
    license text NOT NULL DEFAULT '' CHECK (length(license) <= 256),
    sha256 text CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    accepted_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
"#,
    down: "DROP SCHEMA train CASCADE;",
}];

/// The Context Mode work history (CFA4-APP-CONTEXT-MODE-001 C2-1). A durable, searchable record of
/// events, jobs, exports, QC reports and tool outputs; opt-in (`ctx.enabled`), kept 30 days by
/// default, never part of the daily backup. No foreign key leaves the schema (one migration owner
/// per schema): `ref_id` names a task, job or audit event by value, as text. A body over 64 KiB
/// lives in a file named by its SHA-256 (`ctx.blob` is the ledger of those files); no row is
/// ever evicted by size, only by the retention rule or `ctx.purge`. Time is `timestamptz`; a
/// timeline anchor is `cfa4_time::Tick` as `bigint`, half-open like `TimeAnchor`.
///
/// The trigram index and `ctx.fold` need `pg_trgm` and `unaccent`; they are created by
/// [`ensure_ctx_search`], not by a numbered step, so a cluster without the extensions still migrates
/// and search falls back to `ILIKE`.
const CTX: &[Step] = &[Step {
    version: 1,
    up: r#"
CREATE SCHEMA ctx;
CREATE TABLE ctx.entry (
    id uuid PRIMARY KEY,
    project_ref text NOT NULL CHECK (length(project_ref) BETWEEN 1 AND 4096),
    ts timestamptz NOT NULL DEFAULT now(),
    source text NOT NULL CHECK (source IN ('event', 'job', 'task', 'export', 'qc', 'tool')),
    level text NOT NULL CHECK (level IN ('info', 'warning', 'error')),
    title text NOT NULL CHECK (length(title) BETWEEN 1 AND 512),
    body text NOT NULL DEFAULT '' CHECK (length(body) <= 65536),
    body_sha256 text CHECK (body_sha256 ~ '^[0-9a-f]{64}$'),
    body_size bigint NOT NULL DEFAULT 0 CHECK (body_size >= 0),
    ref_kind text CHECK (ref_kind IN ('job', 'task', 'export', 'qc', 'audit')),
    ref_id text CHECK (length(ref_id) BETWEEN 1 AND 256),
    anchor_start bigint,
    anchor_end bigint,
    tsv tsvector GENERATED ALWAYS AS (to_tsvector('simple', title || ' ' || body)) STORED,
    CHECK ((ref_kind IS NULL) = (ref_id IS NULL)),
    CHECK ((anchor_start IS NULL) = (anchor_end IS NULL) AND (anchor_start IS NULL OR anchor_start < anchor_end))
);
CREATE INDEX entry_project_ts ON ctx.entry (project_ref, ts DESC);
CREATE INDEX entry_source ON ctx.entry (project_ref, source, ts DESC);
CREATE INDEX entry_ref ON ctx.entry (ref_kind, ref_id) WHERE ref_kind IS NOT NULL;
CREATE INDEX entry_tsv ON ctx.entry USING gin (tsv);
-- the ledger of body files `<data dir>/ctx/<sha[0..2]>/<sha256>`; no eviction, only retention and purge
CREATE TABLE ctx.blob (
    sha256 text PRIMARY KEY CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    size bigint NOT NULL CHECK (size >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    last_read_at timestamptz
);
-- NULL days: nothing is deleted automatically, the person purges by hand
CREATE TABLE ctx.retention (
    project_ref text PRIMARY KEY CHECK (length(project_ref) BETWEEN 1 AND 4096),
    days integer CHECK (days BETWEEN 1 AND 3650),
    updated_at timestamptz NOT NULL DEFAULT now()
);
"#,
    down: "DROP SCHEMA ctx CASCADE;",
}];

/// Project memory (CFA4-AGENTIC-INTELLIGENCE-001 6.3 and 6.5, E1 store part and E2). This is primary
/// data, not derived. Every table has a project column and forced row-level security on the
/// transaction setting `cfa4.project_uuid`: without a valid setting there is no row and no write.
/// Composite keys make a relation across two memory spaces impossible. No foreign key leaves the
/// schema. The vector index waits for the pgvector gate (PG-4); search is text until then.
const PMEM: &[Step] = &[Step {
    version: 1,
    up: r#"
CREATE SCHEMA pmem;
CREATE FUNCTION pmem.uuid7() RETURNS uuid LANGUAGE sql VOLATILE AS $f$
    SELECT encode(
        set_bit(set_bit(
            overlay(uuid_send(gen_random_uuid()) PLACING substring(int8send((extract(epoch FROM clock_timestamp()) * 1000)::bigint) FROM 3) FROM 1 FOR 6),
            52, 1), 53, 1),
        'hex')::uuid
$f$;
-- NULL for a missing or malformed setting: every policy then matches nothing
CREATE FUNCTION pmem.current_project() RETURNS uuid LANGUAGE sql STABLE AS $f$
    SELECT CASE WHEN current_setting('cfa4.project_uuid', true) ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
        THEN current_setting('cfa4.project_uuid', true)::uuid END
$f$;
CREATE TABLE pmem.registry (
    memory_space_uuid uuid PRIMARY KEY DEFAULT pmem.uuid7(),
    project_uuid uuid NOT NULL UNIQUE,
    state text NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'awaiting_user')),
    -- where the project file was last seen, and the second place while the user has not answered
    project_path text NOT NULL CHECK (length(project_path) BETWEEN 1 AND 4096),
    pending_path text CHECK (length(pending_path) BETWEEN 1 AND 4096),
    storage_root text NOT NULL CHECK (length(storage_root) BETWEEN 1 AND 4096),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (memory_space_uuid, project_uuid),
    CHECK ((state = 'awaiting_user') = (pending_path IS NOT NULL))
);
CREATE TABLE pmem.records (
    memory_space_uuid uuid NOT NULL,
    record_id uuid NOT NULL,
    project_uuid uuid NOT NULL,
    category text NOT NULL CHECK (category IN ('identity', 'requirement', 'architecture', 'decision', 'progress', 'technology_choice',
        'asset', 'workflow', 'validation_result', 'blocker', 'history', 'origin')),
    knowledge text NOT NULL CHECK (knowledge IN ('source_data', 'observation', 'inference', 'verified_fact', 'user_decision')),
    state text NOT NULL CHECK (state IN ('GENERATED', 'PENDING_VALIDATION', 'VALIDATED', 'USER_CONFIRMED', 'REJECTED', 'CONFLICTED', 'SUPERSEDED')),
    content text NOT NULL CHECK (octet_length(content) BETWEEN 1 AND 65536),
    source text NOT NULL CHECK (octet_length(source) BETWEEN 1 AND 4096),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    valid_from timestamptz,
    valid_to timestamptz,
    superseded_by uuid,
    version integer NOT NULL CHECK (version >= 1),
    PRIMARY KEY (memory_space_uuid, record_id),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid),
    FOREIGN KEY (memory_space_uuid, superseded_by) REFERENCES pmem.records (memory_space_uuid, record_id),
    CHECK (knowledge <> 'verified_fact' OR state IN ('VALIDATED', 'USER_CONFIRMED', 'SUPERSEDED')),
    CHECK ((state = 'SUPERSEDED') = (superseded_by IS NOT NULL)),
    CHECK (valid_from IS NULL OR valid_to IS NULL OR valid_from <= valid_to)
);
CREATE INDEX records_recent ON pmem.records (memory_space_uuid, updated_at DESC);
CREATE TABLE pmem.links (
    memory_space_uuid uuid NOT NULL,
    project_uuid uuid NOT NULL,
    from_id uuid NOT NULL,
    to_id uuid NOT NULL,
    PRIMARY KEY (memory_space_uuid, from_id, to_id),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid),
    FOREIGN KEY (memory_space_uuid, from_id) REFERENCES pmem.records (memory_space_uuid, record_id),
    FOREIGN KEY (memory_space_uuid, to_id) REFERENCES pmem.records (memory_space_uuid, record_id),
    CHECK (from_id <> to_id)
);
CREATE TABLE pmem.provenance (
    memory_space_uuid uuid NOT NULL,
    project_uuid uuid NOT NULL,
    record_id uuid NOT NULL,
    source_file text CHECK (octet_length(source_file) <= 4096),
    source_hash text CHECK (octet_length(source_hash) <= 4096),
    tool text CHECK (octet_length(tool) <= 4096),
    model text CHECK (octet_length(model) <= 4096),
    model_version text CHECK (octet_length(model_version) <= 4096),
    run_id text CHECK (octet_length(run_id) <= 4096),
    -- NULL when nothing calibrated it
    confidence_milli integer CHECK (confidence_milli BETWEEN 0 AND 1000),
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (memory_space_uuid, record_id),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid),
    FOREIGN KEY (memory_space_uuid, record_id) REFERENCES pmem.records (memory_space_uuid, record_id)
);
-- every previous state of a record; append-only for the application role
CREATE TABLE pmem.versions (
    memory_space_uuid uuid NOT NULL,
    project_uuid uuid NOT NULL,
    record_id uuid NOT NULL,
    version integer NOT NULL CHECK (version >= 1),
    doc jsonb NOT NULL,
    replaced_by_actor text NOT NULL CHECK (replaced_by_actor IN ('agent', 'system', 'validator', 'user')),
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (memory_space_uuid, record_id, version),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid),
    FOREIGN KEY (memory_space_uuid, record_id) REFERENCES pmem.records (memory_space_uuid, record_id)
);
CREATE TABLE pmem.index_state (
    memory_space_uuid uuid NOT NULL,
    project_uuid uuid NOT NULL,
    embedding_model text NOT NULL CHECK (length(embedding_model) BETWEEN 1 AND 256),
    dims integer NOT NULL CHECK (dims >= 1),
    generation bigint NOT NULL CHECK (generation >= 1),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (memory_space_uuid, embedding_model),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid)
);
-- the operation and the reference to the common hash-chained audit entry; not a second audit
CREATE TABLE pmem.audit (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    memory_space_uuid uuid NOT NULL,
    project_uuid uuid NOT NULL,
    operation text NOT NULL CHECK (length(operation) BETWEEN 1 AND 64),
    record_id uuid,
    audit_ref text CHECK (length(audit_ref) <= 256),
    at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid)
);
CREATE TABLE pmem.agent_memory (
    memory_space_uuid uuid NOT NULL,
    project_uuid uuid NOT NULL,
    agent text NOT NULL CHECK (length(agent) BETWEEN 1 AND 256),
    version integer NOT NULL CHECK (version >= 1),
    content text NOT NULL CHECK (octet_length(content) BETWEEN 1 AND 65536),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (memory_space_uuid, agent, version),
    FOREIGN KEY (memory_space_uuid, project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid)
);
-- an approved transfer: visible to both sides, written by the target
CREATE TABLE pmem.transfer (
    id uuid PRIMARY KEY DEFAULT pmem.uuid7(),
    source_space_uuid uuid NOT NULL,
    source_project_uuid uuid NOT NULL,
    target_space_uuid uuid NOT NULL,
    target_project_uuid uuid NOT NULL,
    record_ids uuid[] NOT NULL CHECK (cardinality(record_ids) BETWEEN 1 AND 10000),
    preview_hash bytea NOT NULL CHECK (octet_length(preview_hash) = 32),
    approved_by text NOT NULL CHECK (approved_by = 'user'),
    at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (source_space_uuid, source_project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid),
    FOREIGN KEY (target_space_uuid, target_project_uuid) REFERENCES pmem.registry (memory_space_uuid, project_uuid),
    CHECK (source_project_uuid <> target_project_uuid)
);
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['registry', 'records', 'links', 'provenance', 'versions', 'index_state', 'audit', 'agent_memory', 'transfer'] LOOP
        EXECUTE format('ALTER TABLE pmem.%I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE pmem.%I FORCE ROW LEVEL SECURITY', t);
        IF t <> 'transfer' THEN
            EXECUTE format('CREATE POLICY project ON pmem.%I USING (project_uuid = pmem.current_project()) WITH CHECK (project_uuid = pmem.current_project())', t);
        END IF;
    END LOOP;
END $$;
CREATE POLICY project_read ON pmem.transfer FOR SELECT
    USING (pmem.current_project() IN (source_project_uuid, target_project_uuid));
CREATE POLICY project_write ON pmem.transfer FOR INSERT
    WITH CHECK (target_project_uuid = pmem.current_project());
"#,
    down: "DROP SCHEMA pmem CASCADE;",
}];

/// What the application role may do in `pmem`: history, audit, transfers and agent experience are
/// append-only, and nothing of a memory is ever deleted by the application except an index state.
const PMEM_GRANTS: &str = "GRANT USAGE ON SCHEMA pmem TO cfa4_app_pmem;
GRANT SELECT, INSERT ON ALL TABLES IN SCHEMA pmem TO cfa4_app_pmem;
GRANT UPDATE ON pmem.registry, pmem.records, pmem.index_state TO cfa4_app_pmem;
GRANT DELETE ON pmem.index_state TO cfa4_app_pmem;";

/// Like [`CTX_SEARCH`], for the memory text search; the same two extensions.
const PMEM_SEARCH: &str = r#"
CREATE OR REPLACE FUNCTION pmem.fold(t text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    AS $f$ SELECT lower(public.unaccent('public.unaccent'::regdictionary, t)) $f$;
CREATE INDEX IF NOT EXISTS records_trgm ON pmem.records USING gin (pmem.fold(content) public.gin_trgm_ops);
"#;

/// Case- and accent-insensitive search needs a function an index may use. `unaccent` is not
/// `IMMUTABLE`, so the migration wraps it with a named dictionary (the documented pattern) and the
/// trigram index is built on the wrapper. Both extensions must be there, created by
/// `cfa4-db-setup` (superuser); without them nothing here runs and the search degrades to `ILIKE`.
const CTX_SEARCH: &str = r#"
CREATE OR REPLACE FUNCTION ctx.fold(t text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE STRICT
    AS $f$ SELECT lower(public.unaccent('public.unaccent'::regdictionary, t)) $f$;
CREATE INDEX IF NOT EXISTS entry_trgm ON ctx.entry USING gin (ctx.fold(title || ' ' || body) public.gin_trgm_ops);
"#;

const LEDGER: &str = "CREATE SCHEMA IF NOT EXISTS cfa4_store;
CREATE TABLE IF NOT EXISTS cfa4_store.migration (
    component text NOT NULL,
    version integer NOT NULL,
    applied_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (component, version)
);";

/// Serialises migrations of concurrent CFA4 processes (a transaction-scoped advisory lock).
const LOCK: &str = "SELECT pg_advisory_xact_lock(4364100)";

async fn applied(client: &tokio_postgres::Transaction<'_>, component: &str) -> Result<u32, StoreError> {
    let row = client
        .query_one("SELECT COALESCE(MAX(version), 0) FROM cfa4_store.migration WHERE component = $1", &[&component])
        .await
        .map_err(StoreError::postgres)?;
    let v: i32 = row.try_get(0).map_err(StoreError::postgres)?;
    Ok(u32::try_from(v).unwrap_or(0))
}

const LEDGER_OWNER: &str = "cfa4_owner_cfa4_store";

pub(crate) async fn up(store: &Store) -> Result<Vec<(String, u32)>, StoreError> {
    let mut client = store.client().await?;
    let mut done = Vec::new();
    for (component, steps) in components() {
        // A cluster set up before `pmem` existed: without its roles the schema would belong to the
        // login and row-level security could not be trusted. It waits for `cfa4-db-setup`.
        if *component == "pmem" && !pmem_roles_ready(&client).await? {
            continue;
        }
        for step in *steps {
            let tx = client.transaction().await.map_err(StoreError::postgres)?;
            role::assume(&tx, LEDGER_OWNER).await?;
            tx.batch_execute(LEDGER).await.map_err(StoreError::postgres)?;
            tx.execute(LOCK, &[]).await.map_err(StoreError::postgres)?;
            if applied(&tx, component).await? >= step.version {
                tx.rollback().await.map_err(StoreError::postgres)?;
                continue;
            }
            let owner = format!("cfa4_owner_{component}");
            role::assume(&tx, &owner).await?;
            let fail =
                |e: tokio_postgres::Error| StoreError::Migration { component: (*component).into(), version: step.version, detail: crate::postgres_detail(&e) };
            tx.batch_execute(step.up).await.map_err(fail)?;
            role::assume(&tx, LEDGER_OWNER).await?;
            let version = i32::try_from(step.version).unwrap_or(i32::MAX);
            tx.execute("INSERT INTO cfa4_store.migration (component, version) VALUES ($1, $2)", &[component, &version]).await.map_err(fail)?;
            tx.commit().await.map_err(fail)?;
            done.push(((*component).to_owned(), step.version));
        }
        ensure_app_privileges(&mut client, component).await?;
        if *component == "ctx" {
            ensure_search(&mut client, "ctx", CTX_SEARCH).await?;
        }
        if *component == "pmem" {
            ensure_search(&mut client, "pmem", PMEM_SEARCH).await?;
        }
    }
    Ok(done)
}

/// False only when the role model is installed and the `pmem` roles are missing from it.
async fn pmem_roles_ready(client: &Object) -> Result<bool, StoreError> {
    let row = client
        .query_one(
            "SELECT NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'cfa4_owner_cfa4_store') \
                OR (SELECT count(*) FROM pg_roles WHERE rolname IN ('cfa4_owner_pmem', 'cfa4_app_pmem')) = 2",
            &[],
        )
        .await
        .map_err(StoreError::postgres)?;
    row.try_get(0).map_err(StoreError::postgres)
}

/// `ctx.fold` or `pmem.fold` and its trigram index, once the schema, `pg_trgm` and `unaccent` exist. Idempotent
/// and not a migration version: a cluster without the extensions skips it and the search uses
/// `ILIKE` (plan CFA4-APP-CONTEXT-MODE-001, D-L4). `ctx.stats` reports the degraded state.
async fn ensure_search(client: &mut Object, component: &str, sql: &str) -> Result<(), StoreError> {
    let tx = client.transaction().await.map_err(StoreError::postgres)?;
    let row = tx
        .query_one(
            "SELECT (SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = $1)) \
                AND (SELECT count(*) FROM pg_extension WHERE extname IN ('pg_trgm', 'unaccent') AND extnamespace = 'public'::regnamespace) = 2",
            &[&component],
        )
        .await
        .map_err(StoreError::postgres)?;
    let ready: bool = row.try_get(0).map_err(StoreError::postgres)?;
    if !ready {
        tx.rollback().await.map_err(StoreError::postgres)?;
        return Ok(());
    }
    role::assume(&tx, &format!("cfa4_owner_{component}")).await?;
    let fail = |e: tokio_postgres::Error| StoreError::Migration { component: component.into(), version: 1, detail: crate::postgres_detail(&e) };
    tx.batch_execute(sql).await.map_err(fail)?;
    tx.commit().await.map_err(fail)?;
    Ok(())
}

/// Table rights for `cfa4_app_<component>` once that role and the schema exist. Idempotent, and
/// not a migration version: a cluster without the role model (the throw-away superuser) skips it.
async fn ensure_app_privileges(client: &mut Object, component: &str) -> Result<(), StoreError> {
    let app = format!("cfa4_app_{component}");
    let owner = format!("cfa4_owner_{component}");
    let tx = client.transaction().await.map_err(StoreError::postgres)?;
    let row = tx
        .query_one(
            "SELECT (SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)) AND (SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = $2))",
            &[&app, &component],
        )
        .await
        .map_err(StoreError::postgres)?;
    let ready: bool = row.try_get(0).map_err(StoreError::postgres)?;
    if !ready {
        tx.rollback().await.map_err(StoreError::postgres)?;
        return Ok(());
    }
    role::assume(&tx, &owner).await?;
    if component == "pmem" {
        tx.batch_execute(PMEM_GRANTS).await.map_err(StoreError::postgres)?;
        return tx.commit().await.map_err(StoreError::postgres);
    }
    let row = tx
        .query_one(
            "SELECT format('GRANT USAGE ON SCHEMA %I TO %I; GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA %I TO %I; GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA %I TO %I;', $1::text, $2::text, $1::text, $2::text, $1::text, $2::text)",
            &[&component, &app],
        )
        .await
        .map_err(StoreError::postgres)?;
    let sql: String = row.try_get(0).map_err(StoreError::postgres)?;
    if !sql.starts_with("GRANT ") || sql.matches(';').count() != 3 {
        return Err(StoreError::Query { detail: "refusing an unexpected GRANT statement".into() });
    }
    tx.batch_execute(&sql).await.map_err(StoreError::postgres)?;
    tx.commit().await.map_err(StoreError::postgres)?;
    Ok(())
}

pub(crate) async fn down(store: &Store, component: &str) -> Result<Option<u32>, StoreError> {
    let Some((_, steps)) = components().iter().find(|(c, _)| *c == component) else {
        return Err(StoreError::Query { detail: format!("unknown component {component}") });
    };
    let mut client = store.client().await?;
    let tx = client.transaction().await.map_err(StoreError::postgres)?;
    role::assume(&tx, LEDGER_OWNER).await?;
    tx.batch_execute(LEDGER).await.map_err(StoreError::postgres)?;
    tx.execute(LOCK, &[]).await.map_err(StoreError::postgres)?;
    let current = applied(&tx, component).await?;
    if current == 0 {
        tx.rollback().await.map_err(StoreError::postgres)?;
        return Ok(None);
    }
    let Some(step) = steps.iter().find(|s| s.version == current) else {
        return Err(StoreError::Migration { component: component.into(), version: current, detail: "applied by a newer CFA4: no down step here".into() });
    };
    let fail = |e: tokio_postgres::Error| StoreError::Migration { component: component.into(), version: current, detail: crate::postgres_detail(&e) };
    let owner = format!("cfa4_owner_{component}");
    role::assume(&tx, &owner).await?;
    tx.batch_execute(step.down).await.map_err(fail)?;
    role::assume(&tx, LEDGER_OWNER).await?;
    let version = i32::try_from(current).unwrap_or(i32::MAX);
    tx.execute("DELETE FROM cfa4_store.migration WHERE component = $1 AND version = $2", &[&component, &version]).await.map_err(fail)?;
    tx.commit().await.map_err(fail)?;
    Ok(Some(current))
}

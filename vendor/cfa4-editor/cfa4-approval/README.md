# cfa4-approval

F4 of `CFA4-FINAL-PLAN`, the part that does not need the editor's E1: the shared approval core (S1) and the
timeline adapter contract (S4) as pure Rust (layer L2). No UI, database, file, clock or random access; all time
is `cfa4_time::Tick`.

## Scope decision

The plan builds S1 on the editor's **E1** (`plan.prepare` / `plan.commit` / `plan.discard`, atomic and
revision-bound, one undo step; `docs/open-editors-parity.md`). This crate holds the revision check
(`PLAN_REVISION_CONFLICT`) and the prepared-plan types; it still does **not** apply anything to a project.
The engine runs the dry copy, the one undo step, save/reload and the source-media hash check.

## What it contains

| Module | Content |
|---|---|
| `status` | the six states (DRAFT, PENDING_REVIEW, APPROVED, REJECTED, SUPERSEDED, QUARANTINED) and the allowed transitions |
| `ledger` | append-only `ApprovalRecord` log; only a person approves (an agent, a run or the system never writes APPROVED); a critical change needs explicit confirmation; a registered version never changes; approving a newer version supersedes the older one and logs both; refused calls change nothing |
| `ledger::Approved` | a token only the ledger can hand out, for a version that is approved now: the type rule behind "the timeline never receives an unapproved result" |
| `review` (W-1) | baseline, entity-id diff (no cause inferred), approve-all (current becomes baseline, not logged), revert-all (the baseline to restore, one undo step), Tack (range note, question or error; not in the project file, not exported; stale when the range plays differently; follows the content) |
| `session` (W-2) | `begin` (checkpoint, undo lock), stale-commit check, `end` also on failure, `hard`/`warning` findings handed back once |
| `contact` (G-2) | contact-sheet data per scene: takes with prompt, cost (integer micro-units) and quality score |
| `timeline` (S4) | `TimelineAdapter` trait (insert an approved result, compare versions, find references), the five apply modes (replace, append, mix, new layer, nested group), `ProtectedKeys` |
| `plan` (E1) | `PreparedPlan { token, diff }`, `check_revision` → `PLAN_REVISION_CONFLICT`, step and token checks; no project mutation |

## Mapping to what exists

| Contract | Existing |
|---|---|
| every edit goes through a command | `CommandSpec` (`crates/engine/src/commands.rs`); the adapter implementation (in the editor) calls commands, never the project model |
| atomic application, one undo step | E1: engine `plan.prepare` / `plan.commit` / `plan.discard` (`crates/engine/src/plan.rs`) |
| audit entry per transition | `cfa4_audit` (JCS canonical bytes, `event_hash`); the ledger log is the content to audit, wiring is the persistence step |
| artefact versions and hashes | `cfa4-recipe` (F1, PR open) has the same six states and the same transition rules in `artifact.rs` |

## Open, registered (not forgotten)

| Item | Why | Where it goes |
|---|---|---|
| — (done) | Tacks are wired into the editor: `tack.add` / `tack.list` / `tack.remove` (`crates/engine/src/tacks.rs`) and the Qt6 Review Notes panel; session memory only | – |
| `command_batch` `atomic: true` | E1 commands exist; the batch flag is a separate step | later E1 follow-up |
| `TimelineAdapter` in the engine | done: `cfa4_engine::timeline_adapter::SessionTimelineAdapter` applies an approved item through `plan.prepare` + `plan.commit` (one undo step, revision-bound). What remains: an `ArtifactSource` backed by the recipe store; `compare_versions` (needs the Qt A/B view, refuses with `TIMELINE_COMPARE_NOT_AVAILABLE`) | recipe store, Qt A/B view |
| two copies of `ApprovalStatus` (here and in `cfa4-recipe`) | `cfa4-recipe` is in an open pull request (R1.5: no building on it) | after the F1 merge: `cfa4-recipe` re-exports this one |
| persistence of ledger, Tacks and sessions; audit event per transition | the one ledger stays `cfa4-approval`; persistence is the approval/Plan Review owner's, no `agent` schema (FINAL-PLAN ch. 20 X-3, X-4; `story` only for continuity tables, H-25) | F9 |

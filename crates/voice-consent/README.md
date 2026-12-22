# cfa4-voice-consent

Layer L2. M6 of `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1 (D6, R5.12, AC-25, AC-27).

This crate is the **in-memory + JSONL** voice-clone consent ledger. It does **not** write
PostgreSQL, does **not** touch `crates/store/src/migrate.rs`, and does **not** add `ai` schema
migrations (open `#334`, ADR 0025). SQL binding waits for a later, separate step after `#334`.

- **`human_only` (R5.12):** `grant_consent` and `revoke_consent` succeed only for
  `ExecutionOrigin::HumanGui`. MCP, CLI, API, agent and automation callers get
  `ConsentError::HumanOnlyRequired`.
- **Active consent:** `verify_active_consent(speaker_id, scope, now)` requires a matching,
  unrevoked, unexpired record. Revocation locks the speaker immediately (AC-25).
- **Audit chain (AC-27):** RFC 8785 JCS (UTF-16 key order, no whitespace, via `cfa4-audit`)
  and `entry_hash = SHA-256(prev_hash || jcs_payload)`. `verify_chain` detects a one-byte
  mutation, a deleted entry and a reordered chain. JSONL export/import re-reads the file and
  re-validates the chain.
- **No watermark (R3.4):** provenance is the consent id plus the audit hash, not an audio mark.
- **No download (R4.7):** this crate never fetches a model.

Tests: `cargo test -p cfa4-voice-consent`.

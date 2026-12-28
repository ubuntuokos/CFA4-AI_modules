# cfa4-ai-models

CFA4 model manager, phase MM-F1 (plan: `docs/ai/CFA4-MODEL-MANAGER-001.md`, ADR 0008 §2). Layer L2.

This crate is the registry: model records, pinned revisions, artifacts with SHA-256, source trust and
status, the four licence parts, the 13 stored model states, format detection from the bytes, and an
in-memory catalogue with filters. It has **no network and never downloads**: download is a `cfa4-tasks`
task type that calls `cfa4-fetch` only on the user's explicit command.

MM-F2 (first part): `location` — the user-chosen store (no silent default, free-space and writable checks, XDG only as a suggestion), `cfa4-models/`, `.staging/`, `.quarantine/` under the chosen root, hash-checked promotion by rename, one copy per hash, quarantine that never overwrites.

MM-F3 (first part): `import` — `import_staged` checks size, SHA-256, the real format and structure of a staged file, runs the `Scanner` (modelscan, D11) for pickle and HDF5, then promotes, quarantines (findings, per-hash user override) or refuses (file stays in staging); no scanner installed means pickle/HDF5 import is refused, other formats work (AC-28).

MM-F2c: `relocate` — explicit move of one model or a whole store between chosen stores (AC-25): hash-checked before and after, space check, refused while in use, never overwrites, source removed only after the target is verified. The PostgreSQL `ai.model*` tables are in `cfa4-store` (PG-3).

MM-F3b: `modelscan` — `ModelscanRunner`, the real `Scanner`: the pinned ProtectAI modelscan runs in a closed child process (cleared environment, no stdin, own network namespace through `unshare --net`, never unconfined, time limit, output cap); exit codes and the JSON report map to `ScanOutcome` (no readable report or scan error is never `Clean`). Installing modelscan stays a later, user-approved step.

MM-F5: `acceptance` (the user's one-time acceptance of a model's terms, everywhere or per project, tied to model and weight hash; mirrors `ai.license_acceptance`) and `suggest` (AC-26: card for a missing model, substitutes with installed ones first for a discontinued or unknown one; pure data, nothing is downloaded or started). The UI and the download task (MM-F4) call these.

AUDIO-LAYER F3: `audio` — P0 catalogue (Piper `hu_HU-imre`, Whisper ggml-base, Silero VAD, Kokoro-82M) with pinned SHA-256 and language coverage (Kokoro-82M is not `hu`). TTS model choice is `RoutePort` in `cfa4-audio-pipeline` (K5), not a separate selector in this crate. `CC-BY-NC` and `NOASSERTION` weights warn and need one `license_accepted`; they never hard-block (U1). `refuse_auto_download` is the R4.7 gate. Missing or wrong SHA-256 is refused.

AUDIO-LAYER M6: P1 Voice Studio metadata (`qwen3-tts-1.7b` `NOASSERTION` / NOT VERIFIED, `f5-tts-v1` and OmniVoice `CC-BY-NC`) with the same U1 warning + one-time acceptance. Clone-capable rows set `requires_voice_consent`. No weight is bundled and nothing is downloaded.

Next: MM-F3 import, scan (modelscan, D11) and managed download; llmfit verdicts (D10, AC-27).

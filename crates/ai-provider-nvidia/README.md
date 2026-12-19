# cfa4-ai-provider-nvidia

NVIDIA Build catalogue adapter, phase **F1** of `CFA4-NVIDIA-BUILD-MODEL-MANAGER-001` (plan: `ubuntuokos/CFA4-Plans`,
owner-approved 2026-12-19). Layer L2. **Metadata only: no network, no download, no scraping, no start of anything.**

- `Snapshot::parse` / `Snapshot::import_file` read a catalogue snapshot the **user imports** (CFA4-internal, versioned JSON,
  `format: cfa4-catalog-snapshot`, `version: 1`, `provider: nvidia_build`; sample: `tests/fixtures/valid-snapshot.json`).
  Size, entry count, field lengths and characters are bounded; unknown fields (so a `download_url`, a hash or an endpoint)
  are refused; one bad entry refuses the whole snapshot.
- Every `CatalogEntry` carries the provenance: the snapshot's SHA-256 (first link of snapshot hash -> model -> artifact hash),
  the check time, and what the source *claims* (`asserted`, licence, context size). What the source does not say is `None`
  ("unknown"), never guessed. CFA4's own measurements are stored elsewhere and never mixed in (plan §6c.5).
- `is_stale` / `Snapshot::stale_entries` mark entries not checked within a user-chosen age; they are never dropped.
- `CatalogEntry::model_key` gives the model-manager key `nvidia-build/<upstream id>`; a catalogue entry is at most
  `discovered` (plan §6c.3). The licence the source states warns and asks the user's one-time acceptance later (D2); it never blocks here.

Not in F1 (on purpose): the aligned PostgreSQL migration and merging with `ai-model-registry` (F2, needs the MAGNITUDE host's
agreement), the signed index fetched by `cfa4-fetch` on the user's command (a later step; it needs the signing key and the
official terms), Blueprints (F8), the Qt6 views (F6).

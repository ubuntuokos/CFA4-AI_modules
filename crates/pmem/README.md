# cfa4-pmem

Project memory core (layer L2), pure logic: no database, no I/O, no `unsafe`. Plan:
`CFA4-AGENTIC-INTELLIGENCE-001` chapter 6 (in `CFA4-Plans`).

- `ProjectUuid`, `MemorySpaceUuid`, `RecordId`: canonical UUIDv7. A name or a path identifies nothing.
- `ProjectContext`: every memory operation needs one; it exists only for the registered, active
  space of the open project.
- `Record`: twelve categories, five knowledge types, seven states. An agent's record starts
  `Generated`; a verified fact is validated with evidence or confirmed by the user; what the user
  confirmed only the user rejects or supersedes; `Rejected` and `Superseded` are final.
- `TransferPlan`, `check_import`: nothing crosses projects without the user approving a preview, and
  then only as new copies; a backup restores into its own project, whole or not at all.

The `pmem` schema, its row-level security and `pmem.registry` belong to `cfa4-store`
(`PmemStore`), which enforces the same boundary in the database.

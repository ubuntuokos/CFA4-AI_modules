# cfa4-ai-admission

AC-07 (resource handling) of `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001`, plan sections 7 (O4) and 14.

Before a model is loaded, `AdmissionController::admit` compares the job's `ResourceEstimate` with a
`ResourceSnapshot` (RAM, VRAM, disk; minus a reserve and minus what running jobs already hold) and
answers with a `Decision`:

| Decision | Meaning | Job state |
|---|---|---|
| `Admit` | fits; the resources are reserved until the `Reservation` is dropped | `LoadingModel` |
| `Defer` | does not fit *now*; options: queue, scheduled run | `WaitingForResources` |
| `Reject` | can never fit, or the policy forbids it | `BlockedByPolicy` |

The function never disappears: a shortfall is a queue/warning/scheduled-run offer, not an
error and not an OOM. The language-model verdict comes from `cfa4-ai-llmfit` (through the
`FitAdvisor` trait); a model llmfit does not know, and every non-language model, is decided by the
estimate alone. Reservations are what stop two concurrent jobs from both "fitting" the same memory.

Status: unit-tested with mock probe and mock advisor only. Measurement on the reference machine
and any VRAM figure need a GPU: **Blocked** (`docs/development/deferred-physical-tests.md`). The
system probe reports no VRAM, so a GPU job is rejected with an explanatory message (CPU stays available).
The Job Manager (AC-06) is another project (ACS-6) and calls this crate; nothing here depends on it.

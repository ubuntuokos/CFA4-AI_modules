# ADR 0023 – Audio AI illesztés: `cfa4-tasks`/ACS, `JobPhase`, 12 GB / 16 GB padló (U2, U3, U5)

**Állapot:** ELFOGADVA a `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1 U2, U3, U5 döntései alapján.
**Terv:** FINAL 1.1 §4.1, §7.1, D4.
**Kapcsolódó:** `CFA4-AI-JOBS-001`, `CFA4-MODEL-MANAGER-001` 3.1, `CFA4-NVIDIA-BUILD-MODEL-MANAGER-001` D3, `CFA4-DEV-OPENSET-LLM-002` C1.

## 1. U2 – egyetlen erőforrás-ütemező

Minden audio-inferencia a meglévő láncon fut:

1. `cfa4-tasks` / ACS: tartós feladat, lease, cancel a sorban.
2. `cfa4-ai-jobs`: `JobPhase` életciklus, `FailureKind`.
3. `cfa4-runtime-supervisor` / worker-felügyelet: gyerekfolyamat, crash/OOM.

Külön Audio GPU Scheduler **nincs**. Az F2 adapter a worker-szerződést adja; a sorba állítás és a VRAM-befogadás F3. Az adapter és a worker nem kerülheti meg a Job Managert termékúton: a nyilvános belépő az `InferenceRuntime`.

## 2. U3 – állapotok

A 14 tárolt modellállapot (`discovered` … `removed`, `cfa4-ai-models`) **nem változik**. Párhuzamos audio-állapotnév tilos.

A futási fázis a meglévő `cfa4-ai-jobs::JobPhase`:

| `cfa4-ai-runtime-api::JobState` | `JobPhase` |
|---|---|
| `Created`, `Validating`, `Queued` | `pending` |
| `ResourceAdmission`, `WaitingForResources`, `BlockedByPolicy` | `preparing_model` |
| `LoadingModel` | `loading` |
| `Running`, `Streaming` | `running` |
| `Finalizing` | `finishing` |
| `Completed` | `succeeded` |
| `Failed`, `RuntimeFault`, `Recovering` | `failed` |
| `Cancelling`, `Cancelled` | `cancelled` |

A worker belső lépései (`load` / `run` / `cancel`) ezekre képződnek; új adatbázis-enum nincs.

## 3. U5 / D4 – AI-hardverpadló

- Padló: **12 GB VRAM** és **16 GB RAM**.
- A padló alatt **nincs** önálló CPU-s AI-út az `audio.cpp` workerben: a natív és a mock AI backend `ResourceRejected`.
- Az AI-mentes DSP és a formant TTS ettől független (editor).
- A meglévő candle Whisper / Kokoro CPU tartalék **nem** ennek a PR-nek a tárgya; D4 szerint a padló felett az elsődleges út a GPU-s worker.
- Tesztek injektált `HardwareSnapshot`-tal futnak; a termékút a `/proc/meminfo` RAM-ot és a detektált VRAM-ot nézi. Ha a VRAM nem mérhető, a padló **nem** teljesül (szűk olvasat, R0.1).

## 4. Cancel és crash

- Cancel: a worker megkapja a `cancel` sort; a mock megszakad; a v0.9.9 natív ABI-n nincs `cancel_session`, ezért a futó natív hívás után a session eldobható, a folyamat pedig leállítható.
- Crash: a worker saját process group; a szülő túléli, `EngineCrashed`.

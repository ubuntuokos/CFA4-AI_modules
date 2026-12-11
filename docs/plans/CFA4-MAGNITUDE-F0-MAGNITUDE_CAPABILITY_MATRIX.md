# MAGNITUDE_CAPABILITY_MATRIX (F0)

**Upstream:** `magnitudedev/magnitude` @ `4df9fb680431bff13e954a5ccfa5dddc2f5b8a7c` · **CFA4:** `CFA4-AI_modules` @ `f03b2b21` · **Állapot:** In Progress (jóváhagyásra)

Státuszok a terv 8.2 pontja szerint: `Present & Verified` · `Present but Unverified` · `Not Present` · `Not Applicable` · `Blocked by License/Platform`.
**Ebben az F0-ban egyetlen képesség sem `Verified`**: ahhoz CFA4-teszt kell (F2+). „Unverified” = a forrásban megtalálható, nem futtattam.
A CFA4 UI-ban minden `Present but Unverified` képesség `Experimental` vagy `Unavailable` (AC-15).

| Képesség (terv 8.2) | Státusz | Bizonyíték a snapshotban | CFA4-megfelelő / megjegyzés |
|---|---|---|---|
| Modellformátum-feldolgozás, tokenizer/processor, metaadat | Present but Unverified | `service/models/src/gguf.rs`, `engine/artifacts`, `engine/templates` (llama.cpp-ból vett MIT natív rész), `engine/chat` | GGUF-központú; a CFA4 `ModelManifest.format` = `gguf` |
| Inference gráf/motor-végrehajtás | Present but Unverified | `engine/executor`, `engine/families/*`, `seismic/*` | csak a felsorolt modellcsaládok (qwen, qwen35, qwen4exp, gemma4, llama, lfm2, nemotron_h, deepseek41, glm5next, inkling2, ergo, muse_glimmer, dflash) |
| CPU backend | Present but Unverified | `seismic/backends/cpu`, `engine/kernels-cpu`; floor: x86-64-v2, glibc 2.35 | F2 első célja |
| CUDA backend | Present but Unverified / **Blocked by License** (NVRTC 12.9 újraterjeszthetősége nem tisztázott) | `seismic/backends/cuda`; cc ≥ 8.0, R525 | csak Vulkan/CPU mellett (R5.3); nincs GPU a környezetben |
| Vulkan backend | Present but Unverified | `seismic/backends/vulkan`; Vulkan 1.3 | gyártófüggetlen út; F5 |
| Metal backend | Not Applicable (Linux-only, R5.1) | `seismic/backends/metal` | nem kerül CFA4-be |
| Eszköz-felderítés és -képesség | Present but Unverified | `seismic/discovery`, `seismic/topology`, `service/server/src/hardware.rs`, `GET /api/v1/hardware(/devices)` | → `enumerate_devices` |
| Modell betöltés/kiürítés, memória-rezidencia | Present but Unverified | `service/server/src/residency/`, `/api/v1/instances`, `engine/executor` | → `load_model`/`unload_model` |
| KV-cache, prefix-cache, érvénytelenítés | Present but Unverified | `engine/scheduler/src/prefix_cache.rs`, `engine/state` | motor-belső; CFA4 nem látja közvetlenül |
| Batch és párhuzamos kérésütemezés | Present but Unverified | `engine/scheduler`, `engine/batching`, `docs/engine/scheduling.md` | csak motor-szintű ütemezés; felhasználói prioritás a CFA4 Job Manageré (terv 3.3) |
| MoE (routing/streaming) | Present but Unverified | `engine/families/qwen4exp`, `deepseek41`, `engine/executor/src/experts/*` | konkrét modellhez kötött |
| Speculatív dekódolás | Present but Unverified | `engine/generation/src/draft_*.rs`, `engine/families/dflash` | „Experimental” a UI-ban |
| Streaming token-események | Present but Unverified | SSE: `engine/serving` (`/v1/chat/completions`), `/api/v1/events` | → `submit_stream`; explicit lezáró-esemény ellenőrzendő (F4) |
| Cancel, timeout, worker-leállítás | Present but Unverified | `engine/src/worker/*`, `service/server/src/worker_process.rs`, `parent_control.rs` | HTTP-kapcsolat zárása = cancel? **nem ellenőrzött** |
| Memóriabecslés, allokációs hiba, helyreállítás | Present but Unverified | `service/server/src/assessment/`, `machine_budget.rs`, `memory_domains.rs`, `/api/v1/model-assessments` | → `assess`; a `confidence` mezőt F3 tölti |
| Helyi HTTP / OpenAI-kompatibilis szolgáltatás | Present but Unverified | `/v1/chat/completions`, `/v1/models`, `/anthropic/v1/messages`, `/openapi.json`, `/health` | csak interop; főút = belső Rust API |
| Szöveggenerálás / chat | Present but Unverified | `engine/chat`, `engine/serving/src/chat.rs` | `TextGeneration`, `ChatCompletion` |
| Strukturált kimenet (nyelvtan/séma) | Present but Unverified | `engine/grammar`, `engine/generation` | `StructuredExtraction` jelölt |
| Képértés (kép bemenet) | Present but Unverified | `engine/chat/src/request.rs` (`ImageInput`; modell nélküli marker → elutasít) | `ImageUnderstanding` modellfüggő |
| Embedding | **Not Present** (nem találtam `/v1/embeddings` útvonalat vagy API-t) | `engine/serving/src` útvonallista | a Media Intelligence nem épülhet erre; külön provider kell |
| Hang-átirat / hanggenerálás | **Not Present** | nincs audio útvonal a serving/chat rétegben | `AudioTranscription`/`AudioGeneration` nem teljesíthető |
| Videóértés | **Not Present** (csak kép) | — | a CFA4 előfeldolgozza a képkockákat |
| Metrikák, naplók, health, diagnosztika | Present but Unverified | `/health` (hitelesítés nélkül), `telemetry.rs` (opt-in OTLP), `engine/src/telemetry.rs` | diagnosztikai export: CFA4 oldalon |
| Modelletöltés/-frissítés (HuggingFace) | **Blocked by policy** (AC-04/S3) | `service/models/src/{download*,hugging_face,upstream_updates}.rs` | kikapcsolandó/izolálandó; F2 STOP-feltétel, amíg nem igazolt |

## Következmény a CFA4 `InferenceTask` felé

Az F1 API 9 feladattípust deklarál. A Magnitude-provider `supported_tasks()` listája a bizonyítottságig csak: `TextGeneration`, `ChatCompletion` (Experimental), `ImageUnderstanding` és `StructuredExtraction` (Experimental, modellfüggő). `Embedding`, `AudioTranscription`, `AudioGeneration`, `VideoUnderstanding` **nem** szerepelhet (Not Present).

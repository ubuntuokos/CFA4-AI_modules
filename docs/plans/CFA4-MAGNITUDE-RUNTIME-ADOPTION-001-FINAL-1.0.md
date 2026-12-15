# CFA4-MAGNITUDE-RUNTIME-ADOPTION-001

## Teljes Magnitude inference-runtime átvételi és CFA4-integrációs fejlesztési terv

**Verzió:** FINAL 1.0  
**Állapot:** **RÉSZBEN MEGVALÓSULT** (2026-12-15) – a terv F1–F4 fázisa részben elkészült, a kód a `CFA4-AI_modules` repóban fut. A terv továbbra sem ad engedélyt új implementációra, repository-módosításra, telepítésre vagy konfigurálásra: az új munka külön indítási engedéllyel indul (AGENTS.md R1.1)  
**Célprojekt:** CinemaFundArchitecture4 (CFA4)  
**Technológiai forrás:** `https://github.com/magnitudedev/magnitude`  
**Licenc kiindulópont:** Magnitude repository Apache-2.0; a ténylegesen átvett források, függőségek, modellfájlok és runtime-elemek licencét külön auditálni kell  
**Célplatform:** Ubuntu/Kubuntu/Ubuntu Studio 26.04, Linux, amd64  
**GUI:** Qt6  
**Elsődleges implementációs nyelv:** Rust  
**Adatbázis:** CFA4 meglévő PostgreSQL; Media Intelligence esetén pgvector  
**Munkamód:** helyi-first, explicit felhasználói kontroll, opcionális runtime, offline működés modellbeszerzés után  
**Utolsó átnézés:** 2026-12-15 (a státusz a kódhoz igazítva, #234 E csomag)

**Megvalósítás állapota (2026-12-15, a crate-ek README-je alapján):**

| Fázis | Állapot | Crate és bizonyíték |
|---|---|---|
| F1 – runtime contract | részben | `cfa4-ai-runtime-api`: típusok, trait-ek, állapotgépek, `mock` runtime, contract-tesztek. Motor nincs bekötve. |
| F2 – engine bring-up | részben | `cfa4-magnitude-adapter`: valódi szolgáltatáson ellenőrizve `probe`, `start` → `Ready`, `health`, `enumerate_devices`, `shutdown` → `Stopped` (2026-12-11, CPU-only gép, modell nélkül). |
| F3 – registry, integritás, erőforrás | részben | `cfa4-ai-model-registry`: regisztráció, SHA-256, licencvárakozás, méretbecslés; az adapter belépési kapuja ezt használja. Betöltés a valódi motoron nincs igazolva. |
| F4 – job manager, streaming | részben | `submit`, `submit_stream`, `cancel_job` és a belépési kapu kész; csak hamis szolgáltatással tesztelve. `load_model`/`unload_model` `AdapterIncompatible`, amíg nincs helyi GGUF. |
| F5–F7 | nem indult | GPU-backendek, Qt6 felület, biztonsági keményítés. |

Külön folyamat: `cfa4-ai-service` (tulajdonosi döntés, 2026-12-12) – loopback HTTP a `127.0.0.1`-en, token, scripted mock runtime; az editor még nem hajtja, a valódi motor útja helyi GGUF-ra vár.

---

## 1. Vezetői összefoglaló

A terv a Magnitude inference-runtime teljes, CFA4 által kontrollált átvételét határozza meg. A cél nem egy Magnitude CLI vagy külső daemon egyszerű meghívása, hanem egy CFA4-be integrált, verziózott és felügyelt lokális inference-runtime kialakítása, amelynek engine-, scheduling-, model-residency-, hardver-backend- és kiszolgálási képességei a CFA4 saját runtime- és provider-rétegén keresztül érhetők el.

A „teljes runtime átvétele” **nem jelent korlátlan upstream-forrásmásolást vagy változatlan, ellenőrizetlen vendég-runtime beépítését**. A teljes funkcionális runtime-scope átvételét jelenti, de minden átvett komponensnek CFA4-kompatibilis adapteren, licencellenőrzésen, security gate-en, reprodukálható builden és tesztelt API-n keresztül kell működnie. A terv első fázisában az upstream Magnitude belső Rust-moduljai nem közvetlenül CFA4 üzleti logikájába kötődnek: a CFA4 runtime facade és backend boundary biztosítja a leválasztást.

A Magnitude fő értéke CFA4 számára:
- lokális modell-inferencia különféle hardvereken;
- GPU VRAM, rendszermemória és háttértár erőforrásainak figyelembevétele;
- modellbetöltés, residency, inference scheduling és worker-felügyelet;
- CPU, CUDA, Vulkan és más upstream által támogatott backendek lehetősége;
- OpenAI-kompatibilis API és belső runtime-hívási lehetőség;
- MoE, cache, speculative decoding és más engine-optimalizációk – kizárólag akkor, ha a konkrét upstream verzióban elérhetők, licenceltek és CFA4 tesztekkel igazoltak.

A CFA4 továbbra is a saját AI Model Manager, AI Job Manager, Qt6 UI, adatkezelés, biztonsági szabályok és workflow-k gazdája. A Magnitude runtime nem válhat második projekt-adatbázissá, nem tölthet le modellt automatikusan, nem kényszeríthet felhős szolgáltatást, és nem kapcsolhat ki funkciókat pusztán gyengébb hardver miatt.

---

## 2. Célok, hatókör és kizárások

### 2.1 Célok

1. A Magnitude inference-runtime teljes, CFA4 által felügyelt funkcionális átvétele.
2. Rust-alapú, stabil CFA4 runtime API kialakítása az upstream változásaitól való leválasztásra.
3. Modellbetöltés, inference, streamelt kimenet, cancel, timeout, worker lifecycle, resource assessment és backend-választás CFA4-szintű kezelése.
4. A runtime használata az AI Video Tools, AI Audio Tools, Media Intelligence és későbbi agent/workflow feladatok számára.
5. Opcionális, helyi és offline-first üzem, explicit modellletöltési és runtime-aktiválási kontroll.
6. Reprodukálható build, tesztelhető runtime, biztonsági és licenc-gate-ek.
7. Közös CFA4 AI job- és model management, különböző inference provider-ek együttélésével.

### 2.2 Scope

- Magnitude engine/runtime funkcióinak CFA4 adapteren keresztüli átvétele.
- Magnitude/Seismic backendek és támogatott device runtime-ok auditált integrációja.
- Runtime process/service supervision és belső Rust API.
- Modellkatalógus és modellállapotok integrációja a CFA4 AI Model Managerrel.
- Resource assessment, device selection, queue, cancellation, timeout, fallback és observability.
- OpenAI-compatible lokális API kliens csak kompatibilitási/interop rétegként; a fő CFA4 integráció belső Rust API.
- Runtime és modellek explicit felhasználói telepítése/aktiválása.
- CFA4 UI és workflow integration design.

### 2.3 Nem cél

- CFA4 Windows, macOS vagy Android port.
- Automatikus modellletöltés, modellfrissítés vagy harmadik féltől származó binary telepítés.
- Kötelező felhős inference vagy telemetry.
- Magnitude saját adatbázisának projekt-adatbázisként használata.
- A Magnitude CLI vagy desktop alkalmazás CFA4 GUI-ként történő használata.
- OxiMedia bevezetése.
- Közvetlenül a Qt6 UI-ból engine-, CUDA-, Vulkan- vagy HTTP-hívás.
- Upstream Magnitude repository módosítása.
- Bármilyen implementáció, telepítés vagy CFA4 repository-módosítás ezen terv jóváhagyása nélkül.

---

## 3. CFA4 architekturális illesztés

### 3.1 Fő komponensek

```text
┌─────────────────────────────────────────────────────────────┐
│ CFA4 Qt6 GUI                                                 │
│ AI Model Manager | AI Video Tools | AI Audio Tools           │
│ Media Intelligence | Job Monitor | Runtime Settings          │
└──────────────────────────────┬──────────────────────────────┘
                               │ Qt/Rust application boundary
┌──────────────────────────────▼──────────────────────────────┐
│ CFA4 AI Application Services                                │
│ Workflow adapters | Result/asset handling | user consent     │
└──────────────────────────────┬──────────────────────────────┘
                               │
┌──────────────────────────────▼──────────────────────────────┐
│ CFA4 AI Job Manager                                          │
│ Queue | priorities | deadlines | cancel | retry | audit      │
└──────────────────────────────┬──────────────────────────────┘
                               │
┌──────────────────────────────▼──────────────────────────────┐
│ CFA4 Magnitude Runtime Facade (Rust)                         │
│ Lifecycle | Model registry | Inference | Streaming            │
│ Resource admission | Device routing | telemetry | policy      │
└───────────────┬───────────────────────────────┬──────────────┘
                │                               │
┌───────────────▼──────────────┐  ┌─────────────▼──────────────┐
│ Magnitude Engine Adapter     │  │ CFA4 Runtime Safety Layer  │
│ upstream engine API/bridge   │  │ limits | auth | audit      │
└───────────────┬──────────────┘  └────────────────────────────┘
                │
┌───────────────▼─────────────────────────────────────────────┐
│ Magnitude runtime + Seismic/device abstraction                │
│ CPU | CUDA | Vulkan | other upstream-supported backend       │
└──────────────────────────────┬──────────────────────────────┘
                               │
┌──────────────────────────────▼──────────────────────────────┐
│ Local model files | GPU/CPU/RAM | CFA4-managed model paths    │
└─────────────────────────────────────────────────────────────┘
```

### 3.2 Határfelületek

- **Qt6 → CFA4 application services:** Qt signals/slots vagy a projekt által elfogadott Rust-Qt binding. A GUI nem hívhat Magnitude belső API-t közvetlenül.
- **Application services → AI Job Manager:** minden inference és model-load művelet CFA4 jobként vagy kontrollált runtime lifecycle műveletként jelenjen meg.
- **AI Job Manager → Runtime Facade:** Rust async API, strukturált request/response, cancellation token, deadline és resource policy.
- **Runtime Facade → Magnitude:** upstream API/bridge, verziózott adapter. A CFA4 adapter ne függjön instabil, nem publikált upstream belső típusoktól, kivéve ha az adott upstream snapshot rögzített és a belső API-függés külön elfogadott.
- **Runtime → OS/device:** backend specifikus rész, izolált build- és runtime-profilokkal.
- **Runtime metadata → PostgreSQL:** CFA4 job, model reference, audit és eredmény metaadatok. Modellbinárisok és runtime cache nem kerülhetnek PostgreSQL-be.

### 3.3 Javasolt Rust crate határok

A pontos elnevezések a CFA4 repository meglévő workspace-szerkezetéhez igazítandók, a tervben szereplő felelősségi szétválasztás kötelező.

- `cfa4-ai-runtime-api`: stabil, engine-agnosztikus típusok és trait-ek.
- `cfa4-ai-job-manager`: queue, scheduling, retry/cancel, job persistence.
- `cfa4-magnitude-adapter`: Magnitude-specifikus API és verzió-kompatibilitás.
- `cfa4-runtime-supervisor`: runtime lifecycle, process/worker felügyelet, health checks.
- `cfa4-ai-model-manager`: modell-azonosítás, path, hash, licencek, readiness.
- `cfa4-resource-assessor`: CPU/RAM/VRAM/storage/device assessment.
- `cfa4-ai-workflow-bridge`: Video Tools, Audio Tools, Media Intelligence workflow adapter.
- `cfa4-runtime-security`: endpoint, secrets, permission policy, audit és input/output korlátozások.

A runtime facade nem duplikálhatja a CFA4 Job Manager üzleti logikáját. A Magnitude engine belső queue-ja csak engine-level schedulingre használható; felhasználói prioritás, workflow dependency, cancellation és audit a CFA4 Job Managerben marad.

---

## 4. Konkrét Rust interfészjavaslat

Az alábbi interfészek **tervezési szerződések**, nem kész vagy a Magnitude upstream API-ból ellenőrzött kód. A konkrét upstream metódusokhoz a kiválasztott commit/tag API-audit szükséges. A CFA4 saját API-ja ettől függetlenül stabilan definiálható.

### 4.1 Alap típusok

```rust
use std::{path::PathBuf, time::Duration};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub type RuntimeId = String;
pub type ModelId = String;
pub type JobId = String;
pub type DeviceId = String;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeVersion {
    pub cfa4_adapter_version: String,
    pub upstream_magnitude_revision: String,
    pub engine_abi: Option<String>,
    pub build_profile: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RuntimeState {
    NotInstalled,
    Disabled,
    Starting,
    Ready,
    Degraded { reason: String },
    Stopping,
    Stopped,
    Failed { code: String, message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BackendKind {
    Cpu,
    Cuda,
    Vulkan,
    Metal, // CFA4 Linux buildben nem engedélyezett; upstream enum/metadata miatt lehet felismerhető
    Other { name: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceDescriptor {
    pub id: DeviceId,
    pub backend: BackendKind,
    pub name: String,
    pub vendor: Option<String>,
    pub total_memory_bytes: Option<u64>,
    pub available_memory_bytes: Option<u64>,
    pub is_available: bool,
    pub capability_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceEstimate {
    pub model_bytes: u64,
    pub estimated_ram_bytes: Option<u64>,
    pub estimated_vram_bytes: Option<u64>,
    pub required_disk_bytes: u64,
    pub confidence: EstimateConfidence,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EstimateConfidence {
    ExactMetadata,
    RuntimeAssessment,
    Heuristic,
    Unknown,
}
```

### 4.2 Model manifest és readiness

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifest {
    pub id: ModelId,
    pub display_name: String,
    pub local_path: PathBuf,
    pub format: String,
    pub file_size_bytes: u64,
    pub sha256: Option<String>,
    pub source_uri: Option<String>,
    pub model_license: Option<String>,
    pub accepted_license: bool,
    pub user_installed: bool,
    pub runtime_compatibility: Vec<String>,
    pub task_capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ModelState {
    Unknown,
    Registered,
    MissingFiles,
    HashMismatch,
    LicensePending,
    Assessing,
    Incompatible { reason: String },
    ResourceInsufficient { reason: String },
    Ready,
    Loading,
    Resident,
    Evicting,
    Failed { message: String },
}

#[async_trait]
pub trait ModelRegistry: Send + Sync {
    async fn register_local(&self, manifest: ModelManifest) -> Result<ModelId, RuntimeError>;
    async fn inspect(&self, model_id: &ModelId) -> Result<ModelStatus, RuntimeError>;
    async fn assess(&self, model_id: &ModelId, device: Option<DeviceId>)
        -> Result<ResourceEstimate, RuntimeError>;
    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError>;
    async fn unregister(&self, model_id: &ModelId) -> Result<(), RuntimeError>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelStatus {
    pub manifest: ModelManifest,
    pub state: ModelState,
    pub estimate: Option<ResourceEstimate>,
    pub resident_devices: Vec<DeviceId>,
    pub last_error: Option<String>,
}
```

**Kötelező modellpolicy:** a `register_local` csak már létező, felhasználó által megadott helyi fájlra hivatkozhat. Letöltési URL tárolható tájékoztatásként, de letöltést ez az API nem indíthat. A modell license acceptance és file integrity ellenőrzése a `Ready` állapot előfeltétele.

### 4.3 Runtime lifecycle és engine adapter

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeConfig {
    pub enabled: bool,
    pub allowed_backends: Vec<BackendKind>,
    pub default_device: Option<DeviceId>,
    pub max_parallel_jobs: usize,
    pub max_resident_models: usize,
    pub memory_reserve_percent: u8,
    pub allow_cpu_fallback: bool,
    pub local_only: bool,
    pub startup_timeout: Duration,
    pub shutdown_timeout: Duration,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeHealth {
    pub state: RuntimeState,
    pub version: RuntimeVersion,
    pub active_jobs: usize,
    pub resident_models: usize,
    pub available_devices: Vec<DeviceDescriptor>,
    pub warnings: Vec<String>,
}

#[async_trait]
pub trait InferenceRuntime: Send + Sync {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError>;
    async fn health(&self) -> Result<RuntimeHealth, RuntimeError>;
    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError>;
    async fn load_model(&self, model_id: &ModelId, device: Option<DeviceId>,
        cancel: CancellationToken) -> Result<ModelStatus, RuntimeError>;
    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError>;
    async fn submit(&self, request: InferenceRequest,
        cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError>;
    async fn submit_stream(&self, request: InferenceRequest,
        cancel: CancellationToken) -> Result<InferenceStream, RuntimeError>;
    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError>;
    async fn shutdown(&self) -> Result<(), RuntimeError>;
}
```

`InferenceStream` a CFA4 implementációjában `tokio::sync::mpsc::Receiver<Result<InferenceChunk, RuntimeError>>` vagy a workspace által már használt stream abstraction. A stream vége explicit `finish_reason` mezővel és final usage/metadata eseménnyel záruljon; csendes megszakadás nem tekinthető sikernek.

### 4.4 Inference request/response

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceRequest {
    pub job_id: JobId,
    pub model_id: ModelId,
    pub task: InferenceTask,
    pub input: InferenceInput,
    pub options: InferenceOptions,
    pub device_preference: DevicePreference,
    pub resource_policy: ResourcePolicy,
    pub deadline_ms: Option<u64>,
    pub trace_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InferenceTask {
    TextGeneration,
    ChatCompletion,
    Embedding,
    ImageUnderstanding,
    AudioTranscription,
    AudioGeneration,
    VideoUnderstanding,
    StructuredExtraction,
    Custom { capability: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InferenceInput {
    Text { prompt: String },
    Chat { messages: Vec<ChatMessage> },
    LocalFiles { paths: Vec<PathBuf>, instruction: String },
    Structured { payload: serde_json::Value },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceOptions {
    pub max_output_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub seed: Option<u64>,
    pub stop_sequences: Vec<String>,
    pub stream: bool,
    pub structured_output_schema: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DevicePreference {
    Auto,
    Specific(DeviceId),
    Backend(BackendKind),
    CpuOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ResourcePolicy {
    Interactive,
    Balanced,
    Background,
    Scheduled,
    Strict { max_ram_bytes: u64, max_vram_bytes: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceResponse {
    pub job_id: JobId,
    pub output: InferenceOutput,
    pub finish_reason: FinishReason,
    pub usage: Option<InferenceUsage>,
    pub device_used: Option<DeviceId>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InferenceOutput {
    Text { content: String },
    Json { value: serde_json::Value },
    Embeddings { vectors: Vec<Vec<f32>> },
    Files { paths: Vec<PathBuf>, metadata: serde_json::Value },
    Mixed { text: Option<String>, files: Vec<PathBuf>, metadata: serde_json::Value },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FinishReason {
    Completed,
    Cancelled,
    LengthLimit,
    ToolOrWorkflowBoundary,
    RuntimeError,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InferenceUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub elapsed_ms: u64,
    pub peak_ram_bytes: Option<u64>,
    pub peak_vram_bytes: Option<u64>,
}
```

### 4.5 Runtime provider factory

```rust
#[async_trait]
pub trait RuntimeProviderFactory: Send + Sync {
    fn provider_id(&self) -> &'static str;
    fn supported_tasks(&self) -> Vec<InferenceTask>;
    async fn probe(&self) -> Result<ProviderProbe, RuntimeError>;
    async fn create(&self, config: RuntimeConfig)
        -> Result<Box<dyn InferenceRuntime>, RuntimeError>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderProbe {
    pub available: bool,
    pub version: Option<RuntimeVersion>,
    pub backends: Vec<BackendKind>,
    pub devices: Vec<DeviceDescriptor>,
    pub incompatibilities: Vec<String>,
}
```

A Magnitude provider csak az adapter crate-ben implementálja ezt a trait-et. Más runtime provider-ek (pl. CFA4 meglévő AI provider) változatlanul megmaradhatnak.

### 4.6 Hibakódok és retry policy

```rust
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("runtime not installed or not enabled")]
    RuntimeUnavailable,
    #[error("runtime startup failed: {0}")]
    StartupFailed(String),
    #[error("unsupported model or format: {0}")]
    ModelIncompatible(String),
    #[error("model files missing or integrity check failed: {0}")]
    ModelIntegrity(String),
    #[error("license acceptance required: {0}")]
    LicenseRequired(String),
    #[error("resource admission rejected: {0}")]
    ResourceRejected(String),
    #[error("device unavailable: {0}")]
    DeviceUnavailable(String),
    #[error("request validation failed: {0}")]
    InvalidRequest(String),
    #[error("request timed out")]
    Timeout,
    #[error("request cancelled")]
    Cancelled,
    #[error("engine crashed: {0}")]
    EngineCrashed(String),
    #[error("upstream adapter incompatibility: {0}")]
    AdapterIncompatible(String),
    #[error("security policy rejected request: {0}")]
    SecurityRejected(String),
    #[error("internal runtime error: {0}")]
    Internal(String),
}
```

Retry kizárólag idempotens, átmeneti hibára engedélyezett. `InvalidRequest`, `ModelIntegrity`, `LicenseRequired`, `ResourceRejected`, `SecurityRejected` és `AdapterIncompatible` automatikusan nem retry-olható. Crash után a job újraindítása csak CFA4 Job Manager policy és explicit job-replay safety szerint történhet.

---

## 5. Runtime lifecycle állapotgép

```text
NotInstalled
   │ user installs/validates audited runtime package
   ▼
Disabled ── user enables ──► Starting
                              │ health + backend probe + security checks pass
                              ▼
                            Ready
                              │ recoverable backend/device issue
                              ▼
                           Degraded
                              │ recovery / restart
                              ├──────────────► Starting
                              │
                              │ shutdown request
                              ▼
                           Stopping
                              │ workers stopped, resources released
                              ▼
                            Stopped

Starting ── timeout/crash/security gate failure ──► Failed
Failed ── user repair/retry after diagnosis ─────► Starting
```

### Állapotátmeneti feltételek

- `NotInstalled → Disabled`: runtime telepítőcsomag jelen van, build provenance és hash ellenőrzött, de nincs aktív inference.
- `Disabled → Starting`: felhasználói enable, konfiguráció-validáció, local-only policy, model path és backend policy ellenőrzés.
- `Starting → Ready`: startup timeouton belül sikeres health check, device enumeration, adapter ABI check, security self-test.
- `Starting → Failed`: bármely kötelező gate hibája; nem indulhat csendes fallback vagy hálózati telepítés.
- `Ready → Degraded`: device kiesés, worker crash, memory pressure vagy backend runtime hibája.
- `Degraded → Ready`: recovery és új health check után.
- `Ready/Degraded → Stopping`: shutdown, upgrade vagy user disable.
- `Stopping → Stopped`: minden job cancel/finish policy szerint lezárult, worker leállt, eszközök felszabadultak.
- `Failed → Starting`: user által kezdeményezett, diagnosztizált retry; automatikus végtelen restart tilos.

---

## 6. Modellállapotgép

```text
Unknown → Registered → Assessing
                       ├─► Incompatible
                       ├─► ResourceInsufficient
                       ├─► LicensePending
                       └─► Ready → Loading → Resident → Evicting → Ready

Registered/Ready/Loading/Resident → MissingFiles | HashMismatch | Failed
```

- `Registered`: CFA4 ismeri a helyi manifestet és pathot.
- `Assessing`: format, runtime compatibility, backend support, disk/RAM/VRAM becslés.
- `LicensePending`: modelllicenc nem elfogadott vagy nem dokumentált.
- `Ready`: integrity, license, compatibility és resource checks átmentek.
- `Loading`: runtime model load aktív.
- `Resident`: modell betöltve, inference-re kész.
- `Evicting`: kontrollált unload, nincs aktív request vagy explicit drain folyamat.
- `MissingFiles`/`HashMismatch`: inference tiltott, user repair szükséges.
- `ResourceInsufficient`: inference nem indul, de a funkció CFA4-ben elérhető marad; queue/scheduled run vagy kisebb modell ajánlható.

---

## 7. Inference job állapotgép és queue

```text
Created → Validating → Queued → ResourceAdmission
                              ├─ rejected → WaitingForResources
                              ├─ blocked  → BlockedByPolicy
                              └─ accepted → LoadingModel
                                             ▼
                                          Running
                                  ┌──────────┼──────────┐
                                  ▼          ▼          ▼
                               Streaming  Cancelling  RuntimeFault
                                  │          │          │
                                  ▼          ▼          ▼
                              Finalizing  Cancelled   Recovering
                                  │                     ├─ retry permitted → Queued
                                  ▼                     └─ no retry → Failed
                              Completed
```

### Queue szabályok

- Prioritások: `Interactive`, `Normal`, `Background`, `Scheduled`.
- CFA4 editor UI válaszkészsége védett; háttérjob nem foglalhatja le korlátlanul az összes GPU/CPU kapacitást.
- A job deadline, user cancellation és workflow dependency a CFA4 Job Manager tulajdona.
- A runtime resource admission visszautasíthat vagy későbbi futást javasolhat, de a feature nem tűnhet el a GUI-ból.
- A queue állapotát és várható okát (modell load, GPU memory, worker busy, scheduled) a UI jelenítse meg.
- `WaitingForResources` állapotból automatikus újrapróbálás csak konfigurált backoff és változás-trigger (memory/device/model residency) alapján.
- A job output átmeneti könyvtárban keletkezzen; CFA4 workflow csak validálás után importálja assetként.

---

## 8. Magnitude runtime teljes átvételének módja

### 8.1 Átvételi stratégia

1. **Upstream snapshot rögzítése:** konkrét commit/tag, dependency lock, submodule állapot, build instructions, release notes.
2. **Runtime inventory:** engine, Seismic, backend adapters, model loading, scheduler, worker/service, API, cache és telemetry komponensek funkció- és függőségtérképe.
3. **Boundary audit:** publikus API és belső API elkülönítése; CFA4 adapter szerződések meghatározása.
4. **Build ownership:** CFA4 által reprodukálható build és csomagolás. Upstream binary nem lehet ellenőrizetlen runtime dependency.
5. **Function mapping:** minden upstream runtime capability-hez CFA4 API, UI/workflow használat, test és fallback dokumentálása.
6. **Selective source adoption:** szükséges engine/runtime komponensek forrásalapú átvétele, a teljes runtime funkcionalitás lefedésével, de felesleges desktop/CLI/OS-specific részek nélkül.
7. **Upstream sync policy:** upstream frissítés csak kontrollált vendor update PR-ben; automatikus latest dependency nem engedélyezett.
8. **CFA4 integration validation:** unit, contract, integration, stress, security és hardware tests.
9. **Feature-gated release:** runtime optional package/feature flag, rollback lehetőséggel.

### 8.2 Upstream funkciótérkép

Az upstream verzió vizsgálatakor az alábbi runtime-szolgáltatásokat kötelező felmérni és lefedni:

- model format parsing, tokenizer/processor és model metadata;
- inference graph/engine execution;
- CPU és támogatott GPU backendek;
- device enumeration és device capability;
- model load/unload, memory residency;
- KV cache, prefix cache és cache invalidation;
- batch és parallel request scheduling;
- MoE routing/streaming, ha az upstream engine támogatja;
- speculative decoding, ha támogatott és stabil;
- streaming token/output events;
- cancellation, timeout és worker shutdown;
- memory estimation, allocation failure és recovery;
- local HTTP/OpenAI-compatible service, ha szükséges interop;
- model assessment/compatibility check;
- worker supervision és crash recovery;
- metrics, logs, health check és diagnostic export.

A fenti lista nem állítja, hogy minden elem a kiválasztott upstream commitban rendelkezésre áll. Minden képesség státusza az audit eredményében: `Present & Verified`, `Present but Unverified`, `Not Present`, `Not Applicable`, `Blocked by License/Platform`.

### 8.3 Runtime csomagolási mód

Elsődleges cél a CFA4 által verziózott, opcionális runtime bundle:
- CFA4 runtime adapter és engine build;
- szükséges backend libraries, csak auditált és redistributable licenccel;
- runtime manifest, build provenance, hash és SBOM;
- health-check és diagnostic entry point;
- nincs modell a csomagban;
- nincs auto-download;
- nincs külső hálózati függőség inference közben.

Ha upstream technikai okból külön supervised process szükséges, az csak CFA4 által indított, loopbackre bindolt, autentikált és lifecycle-felügyelt child process lehet. Ez nem változtat a teljes runtime átvétel célján: a process boundary a stabilitás/security izoláció eszköze, nem a CFA4 kontrolljának átadása.

---

## 9. Biztonsági kapuk

### S0 – Projekt- és platform gate

- CFA4 Linux-only, Ubuntu 26.04 amd64 build.
- Qt6 kötelező UI; Rust runtime backend.
- Windows/macOS/Android-only upstream kód nem kerül CFA4 release-be.
- nincs upstream repository módosítás.

**STOP:** platform vagy projekt scope sérülése esetén.

### S1 – Source provenance és supply-chain gate

- rögzített upstream commit/tag;
- minden vendored fájl forrása és licencjelölése;
- lockfile, dependency tree, SBOM;
- build provenance, checksum;
- upstream security advisories áttekintése.

**STOP:** ismeretlen eredetű binary, nem reprodukálható build vagy licenc nélküli komponens.

### S2 – License gate

- Magnitude Apache-2.0 kötelezettségek teljesítése;
- minden transitive dependency license audit;
- CUDA/Vulkan/driver/runtime redistributability vizsgálat;
- model license külön kezelése;
- model manifestben license URI/identifier és acceptance state;
- harmadik fél modellje nem kerül a CFA4 installerbe.

**STOP:** inkompatibilis, hiányzó vagy nem tisztázott licenc.

### S3 – Local-only/network gate

- default local-only;
- inference nem küld promptot, médiát, metadata-t vagy telemetryt külső hostra;
- runtime service csak loopback interfészen;
- external URL és remote provider külön user consent és CFA4 provider policy nélkül tiltott;
- hálózat nélküli inference teszt kötelező.

**STOP:** nem dokumentált külső kapcsolat vagy adatküldés.

### S4 – Endpoint/auth gate

- ha HTTP service szükséges: bind `127.0.0.1` és/vagy `::1`, nem `0.0.0.0`;
- véletlenszerű vagy CFA4 által kezelt session token;
- token permission-restricted config/secret store-ban, logban nem szerepelhet;
- CORS és origin access default deny;
- request size, concurrency, timeout és path allowlist;
- model path traversal és arbitrary file access tiltása;
- service indításakor port collision kezelés; nem szabad ismeretlen processhez csatlakozni.

**STOP:** unauthenticated remote-access vagy arbitrary filesystem exposure.

### S5 – Input/output safety gate

- prompt és multimodal input méretkorlát;
- helyi fájl input explicit workflow path allowlist;
- output path CFA4-managed temporary directory;
- model output nem futtatható automatikusan;
- generált script/command csak inert artifact, külön approval flow nélkül nem végrehajtható;
- JSON/schema output validálás;
- log redaction és PII-sensitive metadata minimization.

### S6 – Resource/availability gate

- RAM/VRAM reserve policy;
- GPU memory pressure és OOM kezelés;
- queue és cancellation;
- UI responsiveness test;
- model load timeout;
- runaway worker és process cleanup;
- kisebb gépen is feature availability; csak teljesítmény-/időfigyelmeztetés és scheduling.

**STOP:** runtime tartósan blokkolja az editor GUI-t vagy uncontrolled resource exhaustiont okoz.

### S7 – Release gate

- all critical tests pass;
- no critical/high unresolved security finding;
- license and SBOM sign-off;
- clean install, offline run, uninstall/rollback validation;
- runtime optional, model-free package;
- user docs és known limitations.

---

## 10. Resource assessment és device routing

### 10.1 Assessment input

- model format és model size;
- quantization, context/window, batch és output limits;
- device total/available VRAM;
- system RAM és CFA4 által fenntartott reserve;
- disk space, cache és temporary output;
- aktív CFA4 render/encode/AI jobs;
- backend capability és driver/runtime version;
- user selected performance profile.

### 10.2 Routing policy

1. `Specific(device)` esetén csak a megadott device használható; eltérés csak user-visible confirmation után.
2. `CpuOnly` esetén GPU runtime nem használható.
3. `Auto` esetén resource assessor ranking: compatibility → free memory → active load → latency profile → user preference.
4. CUDA/Vulkan backend csak a runtime probe és compatibility gate után.
5. CPU fallback csak ha config engedélyezi, és az estimate szerint futtatható; fallback okot és várható lassulást UI mutatja.
6. A fallback nem lehet csendes: a job record tartalmazza a requested/selected backend és device adatot.
7. A GPU-k között load balance és multi-GPU placement csak upstream támogatás és CFA4 hardware acceptance után aktiválható.
8. A kisebb/terhelt gép ne veszítse el a funkciót; várakoztatás, scheduled run, kisebb modell ajánlás és explicit warning a megengedett viselkedés.

---

## 11. CFA4 workflow-integráció

### 11.1 AI Video Tools

- video/image understanding, scene description, caption, metadata extraction és workflow assist.
- runtime inputot csak CFA4 által kijelölt frame/clip/media pathon kap.
- inference output strukturált metadata vagy generált artifact.
- output bekerülhet a CFA4 workflow-ba, de eredeti média nem módosítható destruktívan.

### 11.2 AI Audio Tools

- transcription, audio understanding, text/audio taskok, ha a kiválasztott modell és runtime capability támogatja.
- waveform/audio preprocess CFA4 audio pipeline feladata; Magnitude runtime csak inference engine.
- result timestamped/transcript metadata CFA4 formatban mentendő.

### 11.3 Media Intelligence

- embedding és structured extraction provider API-n keresztül;
- PostgreSQL+pgvector az index és keresési metadata tárolására;
- runtime cache/model state nem pgvector és nem második DB;
- offline CPU/GPU működés és model capability mapping.

### 11.4 AI orchestration / agent workflows

- Magnitude inference provider lehet agent model backend, de a tool execution, permission, approval gate, audit trail és kill switch CFA4 agent runtime tulajdona.
- model outputból érkező tool call nem hajtható végre közvetlenül;
- agent task budget, timeout, model selection és job retry CFA4 szabályozott.

### 11.5 Asset lifecycle

```text
Inference output → temporary artifact → validation
→ user/workflow acceptance → CFA4 asset registry
→ editable timeline/workflow item → provenance + model/runtime metadata
```

Minden generált média és AI output:
- source job ID;
- model ID/version/hash (ha rendelkezésre áll);
- runtime version;
- selected device/backend;
- creation timestamp;
- user/workflow prompt reference (policy szerinti redaction);
- output validation state;
- non-destructive edit history.

---

## 12. Observability és diagnosztika

Runtime log és metric kötelező mezők:
- runtime/provider version, upstream revision;
- job ID, trace ID, model ID;
- lifecycle state és transition;
- backend/device selection;
- load/inference elapsed time;
- estimated és measured RAM/VRAM, ahol elérhető;
- cancellation/timeout/crash reason;
- retry count és retry decision;
- user-visible warning code;
- health status.

Tiltott logadat:
- API/session token;
- teljes prompt vagy user media tartalom default logban;
- személyes vagy érzékeny output automatikus telemetryként;
- remote telemetry opt-in nélkül.

A diagnostic export user által indított, lokális fájlba készül; export előtt preview/redaction.

---

## 13. Tesztelési stratégia

### 13.1 Unit tests

- Rust API request validation;
- runtime/model/job state transition invariants;
- resource admission és reserve math;
- backend selection;
- retry eligibility;
- cancellation/deadline;
- path allowlist és model hash checks;
- license state enforcement;
- output schema validation;
- log redaction.

### 13.2 Contract tests

- CFA4 `InferenceRuntime` trait és Magnitude adapter contract;
- model register/assess/load/unload;
- health/device probe;
- stream chunk ordering és terminal event;
- error mapping;
- upstream API/ABI compatibility;
- OpenAI-compatible bridge, ha beépül.

### 13.3 Integration tests

- runtime start/stop és restart;
- model load → inference → unload;
- parallel jobs és queue priority;
- job cancel stream közben;
- timeout és engine crash;
- backend unavailable → controlled fallback;
- resource insufficient → queue/warning, nem UI feature-disable;
- offline mode, DNS/network disabled;
- CFA4 workflow artifact import és metadata provenance.

### 13.4 Hardware matrix

A release matrix minimum:
- NVIDIA CUDA-capable GPU, supported driver/backend;
- Vulkan device, ha release target;
- CPU-only amd64;
- több GPU-s gép device selection és isolation;
- alacsony VRAM / memory pressure;
- runtime nem támogatott GPU/driver;
- Ubuntu 26.04 amd64 clean install.

A felhasználó konkrét workstation konfigurációja lehet kiegészítő tesztprofil, de nem helyettesíti a minimum hardware matrixot.

### 13.5 Stress és resilience

- hosszú futás és ismételt model load/unload;
- queue saturation;
- párhuzamos inference;
- memory pressure és OOM;
- GPU reset/device loss;
- worker crash;
- app shutdown aktív jobokkal;
- process kill és recovery;
- cache corruption;
- disk full;
- malformed input és oversized request.

### 13.6 Security tests

- loopback binding ellenőrzés;
- auth bypass és token leakage;
- CORS/origin abuse;
- arbitrary path read/write;
- symlink/path traversal;
- malformed JSON, oversized payload, stream flooding;
- log redaction;
- external network egress test;
- model/output artifact path escape;
- malicious prompt/tool output: no automatic execution.

### 13.7 Performance validation

Upstream benchmark számok nem tekinthetők CFA4 acceptance resultnak. CFA4 benchmark:
- cold start;
- model load time;
- warm inference latency;
- throughput;
- peak RAM/VRAM;
- queue wait;
- cancellation latency;
- editor UI responsiveness;
- CPU fallback completion;
- cache/residency effectiveness.

Benchmark eredmény hardver, driver, runtime build, model hash és beállítások rögzítésével tárolandó. Nincs univerzális „X-szer gyorsabb” állítás saját mérések nélkül.

---

## 14. Elfogadási kritériumok (Acceptance Criteria)

### AC-01 – Runtime ownership
A Magnitude runtime CFA4 által verziózott, reproducible buildből telepíthető, és a CFA4 runtime facade-on keresztül működik. Nincs ellenőrizetlen külső daemon vagy binary dependency.

### AC-02 – API contract
A fent meghatározott lifecycle, model registry, inference, stream, cancellation, health és device API-k implementáltak, dokumentáltak és contract tesztekkel fedettek.

### AC-03 – Model integrity
Csak explicit user-registered helyi modellek használhatók. Hiányzó fájl, hash mismatch, nem elfogadott license vagy incompatible format esetén inference tiltott, diagnosztikai hiba látható.

### AC-04 – Local-first
A modell- és inference működés offline teszten sikeres. Nincs automatikus model download, cloud inference vagy telemetry.

### AC-05 – Runtime lifecycle
Start, ready, degraded, stop és failed transitionök helyesek; startup/shutdown timeout és crash recovery tesztelt.

### AC-06 – Job management
Queue, priority, cancellation, deadline, retry és resource admission CFA4 Job Manageren keresztül működik; a runtime nem kerüli meg a CFA4 policy-t.

### AC-07 – Resource handling
VRAM/RAM/disk elégtelenség esetén nincs uncontrolled OOM vagy editor lockup. A job queue/warning/scheduled run lehetőséget ad, a funkció elérhető marad.

### AC-08 – Device routing
Auto/specific/backend/CPU routing helyes, auditálható; fallback user-visible és job metadata-ban rögzített.

### AC-09 – Workflow integration
AI Video Tools, AI Audio Tools és Media Intelligence a közös runtime provider API-t használja; output CFA4 asset/workflow elemként szerkeszthető és provenance-adatai megmaradnak.

### AC-10 – Security
S0–S7 kapuk dokumentált sign-off-fal zártak; nincs critical/high unresolved finding; loopback/auth/input/output controls teszteltek.

### AC-11 – License/supply chain
Minden vendored runtime source és dependency licencelt, SBOM és provenance kész, model license elkülönítve kezelve.

### AC-12 – Test quality
Unit, contract, integration, security, resilience és hardware tests sikeresek. A tesztjelentés tartalmazza a futtatott commitot, buildet, modelleket és hardware-t.

### AC-13 – Optionality and rollback
Magnitude runtime külön feature/package flaggel kikapcsolható; CFA4 többi AI provider és editor működése nem sérül. Rollback dokumentált.

### AC-14 – User control
Runtime enable, model registration, license acceptance, backend preference, resource policy, scheduled execution és diagnostic export felhasználói kontroll alatt áll.

### AC-15 – No false readiness
A GUI és dokumentáció csak tesztelt képességet jelez `Available` státusszal. Unverified upstream capability `Experimental` vagy `Unavailable` státuszú.

---

## 15. Fejlesztési fázisok és STOP/GO kapuk

### F0 – Upstream snapshot és due diligence
- commit/tag kiválasztása;
- architecture/source inventory;
- build reproducibility;
- API/ABI map;
- dependency, license, security, platform audit;
- feature inventory és capability matrix.

**GO:** rögzített, licencelt és buildelhető snapshot.  
**STOP:** nem tisztázott source/license, nem reprodukálható build vagy CFA4 platformon nem használható core.

### F1 – CFA4 runtime contract és adapter skeleton
- `cfa4-ai-runtime-api` trait-ek és típusok;
- error mapping;
- provider factory;
- health/device probe contract;
- state-machine tests.

**GO:** engine-agnosztikus API és contract test pass.  
**STOP:** CFA4 job/model ownership sérül vagy upstream típusok szivárognak az application layerbe.

### F2 – Magnitude engine bring-up
- upstream runtime build CFA4 toolchainben;
- CPU backend first;
- runtime start/stop;
- device/model capability probe;
- diagnostics.

**GO:** CPU inference smoke test, reproducible build, lifecycle pass.  
**STOP:** uncontrolled network dependency, unsafe worker lifecycle vagy core API instability.

### F3 – Model registry, integrity és resource assessment
- local manifest;
- file/hash/license validation;
- model compatibility;
- RAM/VRAM/disk estimates;
- load/unload/residency.

**GO:** model state machine és integrity test pass.  
**STOP:** user consent nélküli download vagy invalid model load.

### F4 – Inference job manager és streaming
- submit/stream/cancel/deadline;
- queue priority;
- retry policy;
- output validation;
- job persistence/audit.

**GO:** contract/integration tests pass, cancellation és timeout igazolt.  
**STOP:** job bypass, uncontrolled retry vagy incomplete stream acceptance.

### F5 – GPU backendek
- CUDA és Vulkan külön build/test profile;
- device enumeration;
- multi-GPU, ha upstream és CFA4 hardware acceptance engedi;
- driver/runtime compatibility;
- fallback policy.

**GO:** backend hardware matrix és security gate pass.  
**STOP:** device selection nem auditálható, driver dependency nem dokumentált vagy crash recovery hibás.

### F6 – CFA4 UI és workflow
- Qt6 Runtime/Model Manager UI;
- Video Tools, Audio Tools, Media Intelligence adapter;
- job monitor, resource warnings, scheduled execution;
- output asset lifecycle.

**GO:** workflow acceptance és UI responsiveness pass.  
**STOP:** GUI közvetlen engine/HTTP hívás, destructive output vagy editor responsiveness regresszió.

### F7 – Security, license, resilience hardening
- S0–S7 sign-off;
- process isolation;
- endpoint hardening;
- fuzz/adversarial tests;
- crash/OOM/network isolation.

**GO:** no critical/high unresolved issues.  
**STOP:** bármely kötelező security gate failure.

### F8 – Release candidate
- optional runtime package;
- SBOM, provenance, documentation;
- clean install/offline tests;
- rollback;
- known limitations;
- benchmark report.

**GO:** AC-01–AC-15 teljesül.  
**STOP:** bármely acceptance criterion hiányzik vagy nem bizonyított.

### F9 – Stabil release és upstream maintenance
- verziózott runtime release;
- upstream update policy;
- regression suite;
- vulnerability response;
- compatibility matrix frissítése.

Upstream update csak külön auditált, tesztelt vendor update-ként fogadható el; automatikus latest tracking nem engedélyezett.

---

## 16. Qt6 UI követelmények

A Runtime panel minimum funkciói:
- runtime állapot és verzió;
- enable/disable és explicit start/stop;
- backend és device list;
- model registration local path pickerrel;
- model integrity/license/readiness;
- resource estimate és warning;
- model load/unload/residency;
- inference job queue, priority, progress, cancel;
- runtime log/diagnostic export;
- local-only és security status;
- scheduled/background run;
- failure details és retry user action.

A UI ne mutasson valótlan, precíz ETA-t, ha a runtime nem szolgáltat megbízható becslést. Ilyenkor „várakozó”, „modellbetöltés”, „folyamatban” és mért elapsed time jelenjen meg.

---

## 17. PostgreSQL és asset metadata

PostgreSQL-ben tárolható:
- runtime/provider version metadata;
- model registry records és local path references;
- model license acceptance audit;
- job state, priority, timestamps, trace ID;
- selected backend/device;
- resource estimate és measured resource usage;
- output artifact references;
- provenance és validation state.

Nem tárolható:
- model binary;
- runtime cache és GPU memory content;
- prompt/media raw content default módon;
- secrets/token;
- runtime saját külön DB-je mint CFA4 authoritative data store.

A pgvector csak Media Intelligence embedding/index use case-ben használható, nem runtime state store-ként.

---

## 18. Dokumentációs és release deliverables

Implementáció során előállítandó:
1. `MAGNITUDE_UPSTREAM_AUDIT.md`
2. `MAGNITUDE_CAPABILITY_MATRIX.md`
3. `MAGNITUDE_LICENSE_SBOM_REPORT.md`
4. `CFA4_MAGNITUDE_RUNTIME_API.md`
5. `CFA4_MAGNITUDE_SECURITY_MODEL.md`
6. `CFA4_MAGNITUDE_TEST_REPORT.md`
7. `CFA4_MAGNITUDE_HARDWARE_COMPATIBILITY.md`
8. `CFA4_MAGNITUDE_BENCHMARKS.md`
9. `CFA4_MAGNITUDE_USER_GUIDE.md`
10. `CFA4_MAGNITUDE_RELEASE_NOTES.md`

Minden dokumentum konkrét upstream commithez, CFA4 commithez és build profilhoz kötendő.

---

## 19. Fejlesztői agentnek átadandó végrehajtási utasítás

A tervet végrehajtó fejlesztői agent:

1. Először csak F0 upstream auditot végezzen, és adjon vissza forrásokkal alátámasztott capability, dependency, license, security és build reportot.
2. Ne írjon kódot, ne módosítsa a repository-t, ne telepítsen és ne konfiguráljon, amíg a felhasználó az F0 eredményt és az implementáció megkezdését külön nem engedélyezi.
3. Ne tekintse a tervben szereplő Rust API-t Magnitude upstream API-nak; ez CFA4 által definiálandó szerződés.
4. Ne állítson upstream capability-t jelenlévőnek, amíg a kiválasztott commitban ellenőrizte és tesztelte.
5. A teljes runtime funkcionalitás átvételét capability matrix alapján bizonyítsa, de ne másolja be a Magnitude desktop/CLI vagy nem CFA4-releváns OS rétegeit.
6. Tartsa meg a CFA4 saját AI Model Manager, Job Manager, security, workflow, Qt6 UI és PostgreSQL ownership szabályait.
7. Minden fázis végén készítsen audit/tesztjelentést, és a következő fázis előtt kérje a STOP/GO döntést.
8. Ne töltsön le vagy telepítsen modellt automatikusan. Model download csak külön, user-controlled dokumentált folyamatként kezelhető.
9. Ne vezessen be felhős inference-t, telemetryt, második DB-t, OxiMedia-t vagy nem engedélyezett platformot.
10. A release állapotot kizárólag bizonyíték alapján jelölje: `Not Started`, `In Progress`, `Verified`, `Blocked`. Ne használjon „kész” vagy „production-ready” megjelölést tesztjelentés nélkül.

---

## 20. Végső döntési összefoglaló

**Javasolt irány:** Magnitude teljes funkcionális inference-runtime átvétele CFA4 által verziózott, Rust-alapú runtime facade és adapter rétegen keresztül; upstream engine és Seismic/device backendek auditált, reprodukálható buildje; CFA4 Job Manager, AI Model Manager, security policy és Qt6 workflow-k megtartása.

**Kötelező első lépés:** F0 upstream snapshot-, capability-, build-, dependency-, license- és security-audit. Ezután külön felhasználói STOP/GO döntés szükséges a kódolás megkezdéséhez.

**Jelen terv nem implementációs engedély.** Nem állítja, hogy a Magnitude runtime már beépült, hogy bármely CFA4 teszt lefutott, vagy hogy a felsorolt upstream képességek egy adott commitban igazoltan rendelkezésre állnak.

**Terv vége.**

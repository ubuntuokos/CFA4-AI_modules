# CFA4 – Az Amperite-integrációs terv értékelése és igazított terve

**Dokumentum:** CFA4-AMPERITE-INTEGRATION-001-ERTEKELES
**Dátum:** 2026-12-17
**Alap:** `ubuntuokos/CFA4-AI_modules` @ `401ffb7` (`feat/cfa4-ai-jobs-wp2-wp6`, 2026-12-16); `ubuntuokos/CFA4-editor` @ `1aa38a0d` (`feat/cfa4-ai-jobs-wp2-wp6`, 2026-12-16)
**Jelleg:** elemzés és javaslat. Ez a dokumentum kódot nem módosít, folyamatot nem indít, fájlt a repókban nem hoz létre.
**Célja:** a harmadik féltől kapott `CFA4-AMPERITE-INTEGRATION-001` v1.0 terv átvizsgálása a CFA4 mai állapota és szabályai ellen, majd a CFA4-hez igazított, jóváhagyásra kész terv (v2.0) elkészítése.

---

## 0. Vezetői összefoglaló és ítélet

1. **Az Amperite adaptálása feltételesen javasolt.** Ez opcionális, alapból kikapcsolt, kizárólag NVIDIA Ampere kártyán futó gyorsító provider a meglévő `cfa4-ai-runtime-api` szerződés mögött. Nem kötelező. Nem az egyetlen inference-út.
2. **A terv jó gondolatokat hoz**, de **nem a mai CFA4-re készült.** Olyan rétegekre épül, amelyek a repóban nem léteznek: „Model Runtime Manager”, „Backend Registry”, `InferenceBackend` trait, `BackendError`, `BackendId`, Strata/Unsloth backend.
3. **A mai CFA4-ben már van inference-runtime szerződés és adapter-minta:** `cfa4-ai-runtime-api` (trait-ek, hibák, állapotgépek), `cfa4-runtime-supervisor` + `cfa4-magnitude-adapter` (felügyelt gyermekfolyamat, loopback, token, rögzített upstream), `cfa4-ai-service` (loopback HTTP), `cfa4-ai-model-registry`, `cfa4-ai-models`, `cfa4-ai-store`, `cfa4-ai-jobs`.
4. **Az Amperite-et ebbe a keretbe kell illeszteni, nem mellé.** Így nem épül párhuzamos backend-regiszter, modellkezelő vagy állapotgép.
5. **Három szabályütközést a tulajdonosnak kell eldöntenie:** R5.3 (NVIDIA-only út), R5.4 (C++/CUDA komponens megtartása), valamint az új projekt-azonosító jegyzékbe vétele (R1.14b).
6. **Az upstream állításokat a rögzített commiton kell ellenőrizni.** A terv validációs hiányai a kapott szövegből származnak. Ezeket ebben a körben nem lehetett commit-pontosan igazolni.
7. **Az RTX A1000 támogatása nem igazolt.** Az upstream README kizárólag `sm_86` kártyákat fogad el (RTX 3060–3090 Ti, A2000–A6000). Az A1000 ebben a listában nincs megnevezve. A referenciagépen az A1000 csak a monitort hajtja.
8. **Release-döntés:** production vagy általános felhasználói engedélyezés a kapuk lezárásáig tilos. A `BLOCKER = STOP` szabály marad.

---

## 1. CFA4 jelenlegi állapot (ellenőrzött tények)

### 1.1 AI-runtime crate-ek a `CFA4-AI_modules` repóban

| Crate | Szerep | Állapot |
|---|---|---|
| `cfa4-ai-runtime-api` (L2) | Motorfüggetlen szerződés: típusok, trait-ek, állapotgépek, hibák | Kész; motor nincs bekötve |
| `cfa4-runtime-supervisor` (L2) | Rögzített szolgáltatás indítása gyermekfolyamatként, loopback, privát token | Kész; hamis szolgáltatással és valódi Magnitude-tal (CPU, modell nélkül) tesztelve |
| `cfa4-magnitude-adapter` (L3) | `InferenceRuntime` és `RuntimeProviderFactory` implementáció a Magnitude szolgáltatás fölött | Részben kész; modellbetöltés és valós inference helyi GGUF-ra vár (`Blocked`) |
| `cfa4-ai-model-registry` (L2) | `LocalModelRegistry`: felhasználói helyi fájlok regisztrálása, SHA-256, licencvárakozás | Kész |
| `cfa4-ai-models` (L2) | Modellkezelő: rekordok, formátum-felismerés, import, karantén, licencek | Részben kész |
| `cfa4-ai-store` | PostgreSQL `ai.*` séma: `ai.job`, `ai.model*`, `ai.license_acceptance` | Kész |
| `cfa4-ai-llmfit` | `llmfit-core` 1.1.22 alapú hardver-verdict (csak nyelvi modell) | Kész |
| `cfa4-ai-service` | Külön AI-szolgáltatás folyamat: loopback HTTP, token, mock runtime | Részben kész; SSE még nincs; az editor még nem hajtja |
| `cfa4-ai-jobs` (L2) | AI-végrehajtási réteg: agent-szerep, döntési hurok, jóváhagyás, handoff | WP1–WP6 kész az ágon |

### 1.2 A meglévő szerződés (`cfa4-ai-runtime-api`)

- **Traits:**
  - `ModelRegistry`: `register_local`, `inspect`, `assess`, `list`, `unregister`.
  - `InferenceRuntime`: `start`, `health`, `enumerate_devices`, `load_model`, `unload_model`, `submit`, `submit_stream`, `cancel_job`, `shutdown`.
  - `RuntimeProviderFactory`: `provider_id`, `supported_tasks`, `probe`, `create`.
- **Hibák:** `RuntimeError` (`RuntimeUnavailable`, `StartupFailed`, `ModelIncompatible`, `ModelIntegrity`, `LicenseRequired`, `ResourceRejected`, `DeviceUnavailable`, `InvalidRequest`, `Timeout`, `Cancelled`, `EngineCrashed`, `AdapterIncompatible`, `SecurityRejected`, `Internal`) és `retry_class()`: csak `Timeout` és `DeviceUnavailable` próbálható újra, és csak idempotens kérésnél; az `EngineCrashed` csak a Job Manager policy szerint.
- **Állapotgépek:** ellenőrzött `transition()` mindháromra.
  - `RuntimeState`: `NotInstalled`, `Disabled`, `Starting`, `Ready`, `Degraded`, `Stopping`, `Stopped`, `Failed`.
  - `ModelState`: `Unknown`, `Registered`, `MissingFiles`, `HashMismatch`, `LicensePending`, `Assessing`, `Incompatible`, `ResourceInsufficient`, `Ready`, `Loading`, `Resident`, `Evicting`, `Failed`. Inference csak `Resident` modellen engedett.
  - `JobState`: `Created` … `Completed`, `Cancelled`, `Failed` (16 állapot).
- **Konfiguráció:** `RuntimeConfig` (`enabled`, `allowed_backends`, `default_device`, `max_parallel_jobs`, `max_resident_models`, `memory_reserve_percent`, `allow_cpu_fallback`, `local_only`, `startup_timeout`, `shutdown_timeout`). A `validate()` megköveteli a `local_only = true`-t, és tiltja a `Metal` backendet.
- **Eszköz:** `DeviceDescriptor` (`id`, `backend`, `name`, `vendor`, `total_memory_bytes`, `available_memory_bytes`, `is_available`, `capability_tags`); `BackendKind`: `Cpu`, `Cuda`, `Vulkan`, `Metal`, `Other`.
- **Kérés:** `InferenceRequest` (`job_id`, `model_id`, `task`, `input`, `options`, `device_preference`, `resource_policy`, `deadline_ms`, `trace_id`); `DevicePreference`: `Auto`, `Specific`, `Backend`, `CpuOnly`; `InferenceResponse` rögzíti a `device_requested` és `device_used` párt, így a fallback nem csendes.
- **Stream:** `InferenceStream` (`tokio` mpsc). A stream csak egyetlen záró `InferenceChunk::Final` eseménnyel érvényes.
- **Modell:** `ModelManifest` (`local_path`, `format`, `file_size_bytes`, `sha256`, `source_uri` csak tájékoztató, `model_license`, `accepted_license`, `user_installed`, `runtime_compatibility`, `task_capabilities`). `RuntimeVersion` mezői: `cfa4_adapter_version`, `upstream_magnitude_revision`, `engine_abi`, `build_profile` (ma Magnitude-specifikus névvel).

### 1.3 A meglévő provider-minta

- `cfa4-runtime-supervisor`: a rögzített szolgáltatást privát gyermekfolyamatként indítja: `serve --bind 127.0.0.1:PORT --instance-id ID --exit-on-stdin-eof --installation …`. A token csak környezeti változóban van (`MAGNITUDE_ICN_AUTH_TOKEN`), a környezet törölt, saját folyamatcsoport, a `MAGNITUDE_ICN_READY {json}` sor ellenőrizve, időkorlátok, leállítás drop-kor. Automatikus újraindítás nincs.
- `packaging/magnitude-version.env`: commit, git tree, archívum SHA-256, upstream tag, toolchain, binary SHA-256. Semmi `latest`, semmi branch. A motor nem kerül a repóba.
- `cfa4-ai-service`: 11 útvonal (`/health`, `/v1/status`, `/v1/runtime/start|stop`, `/v1/devices`, `/v1/models`, `/v1/models/register|load|unload`, `/v1/infer`, `/v1/cancel`). Minden útvonal bearer tokent kér a `/health` kivételével. Licenc-elfogadó útvonal szándékosan nincs (R5.12). SSE nincs.
- Editor oldal (`CFA4-editor/crates/engine/src/ai_runtime.rs`): `aiRuntime.status`, `aiRuntime.start` (`confirmExpert: true` kell), `aiRuntime.stop`. A GUI csak ezeken a parancsokon és a `cfa4-cli serve`-en át éri el a runtime-ot. A szolgáltatás helyét két környezeti változó adja: `CFA4_AI_SERVICE`, `CFA4_MAGNITUDE_INSTALLATION`.
- `cfa4-ai-models` `ModelFormat`: `Onnx`, `Safetensors`, `Gguf`, `Pickle`, `Hdf5`, `Unknown`. **`.basalt` nincs közöttük.**

### 1.4 Referenciagép és döntések

- `docs/development/reference-machine.md`: 2 × Intel Xeon E5-2696 v4, **512 GiB RAM (503,8 GiB használható)**, **RTX A1000 (csak monitor) + RTX A4000 (csak számítás)**, Ubuntu Studio 26.04, AMD64, Wayland, Qt 6.10.2.
- A 615.71.09 driver és a kártyák VRAM-mérete **nincs rögzítve** a referenciagép dokumentumban. Ezeket mérni kell, és a dokumentumba kell írni.
- A `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001` végrehajtási terv **D3 döntése:** az első kiadásban nincs CUDA-profil, csak CPU + Vulkan. CUDA csak külön tulajdonosi döntéssel.
- A `CFA4-AI-JOBS-001` terv szerint a munkát két repó adja: az AI-crate-ek a `CFA4-AI_modules`-ban, a közös szolgáltatások (`tasks`, `store`, `audit`, `approval`, `ctx`, `engine`) a `CFA4-editor`-ban.

### 1.5 A mai munkatér állapota

A munkakönyvtárban `CFA4-AI_modules`, `CFA4-AI_modules-cd`, `-d`, `-e`, `-f` klónok vannak. A `-cd/-d/-e/-f` klónok külön docs-ágak (`docs/cfa4-praison-h*`), nem a fejlesztési munkatér. Az alap a `CFA4-AI_modules` @ `401ffb7` és a `CFA4-editor` @ `1aa38a0d`.

---

## 2. A terv ténnyel javítandó pontjai

| # | A v1.0 terv állítása | A mai tény | Javítás |
|---|---|---|---|
| T1 | „Model Runtime Manager (Rust)” és „Backend Registry” létezik | Ilyen nevű komponens nincs. A réteg crate-ekből áll (`ai-runtime-api`, `ai-service`, `ai-model-registry`, `ai-models`, `ai-store`, `ai-jobs`) | A neveket a crate-nevekre kell cserélni |
| T2 | Saját `InferenceBackend` trait, `BackendId`, `BackendVersion`, `BackendCapabilities`, `BackendHealth`, `BackendError`, saját `RuntimeState`/`ModelState`/`JobState` | Mindez már megvan a `cfa4-ai-runtime-api`-ban | A saját típusokat törölni kell; az adapter a meglévő trait-eket valósítja meg |
| T3 | „Strata / Unsloth / other approved runtimes” a többi backend | Nincs ilyen regisztrált backend a repóban. A **Strata** az Amperite fork-láncának őse (Basalt → Adamant → Strata). Az **Unsloth** nincs a repóban | A sort törölni kell; az egyetlen létező provider a Magnitude (`cfa4-magnitude-adapter`) |
| T4 | Két Xeon, „kb. 515 GB” RAM | 512 GiB (503,8 GiB használható) | Pontos érték a referenciagép doksiból |
| T5 | Az A1000/A4000 kijelzőszerepe a konfiguráció szerint változik | Rögzített adat: A1000 csak monitor, A4000 csak számítás | Rögzített szerep; a terv „display_active” mezője a meglévő `DeviceDescriptor`-ban nincs, és nem is kell |
| T6 | Driver 615.71.09 és 16/8 GB VRAM adott adat | Nincs a referenciagép doksiban | Mérési feladat, nem kiinduló tény |
| T7 | Az Amperite Python 3.12+ és Python segédeszközök kellenek | A Python csak build/segédeszköz az upstreamben | A Python nem kerülhet az integrációs útba; a futtatáshoz csak a kész bináris kell |
| T8 | `chrono::DateTime<chrono::Utc>` a `ResourceSnapshot`-ban | A workspace `chrono`-t használ naptári időre; az idő `cfa4_time::Tick` (R5.10) | Megfigyelési időpont `chrono`-val rendben; a Futási idő `Duration` marad |
| T9 | Automatikus modellletöltés tilos; `.basalt` formátum | A `cfa4-ai-models` nem ismeri a `.basalt`-ot | F0/F3 feladat: formátumfelismerés és import-döntés; átnevezés/konverzió tilos |
| T10 | Feature flag lista (`amperite_*_enabled`) | Ilyen flag-minta nincs a repóban; a minta: `RuntimeConfig.enabled = false`, `confirmExpert`, `Experimental` státusz | A flag-listát erre kell leképezni (lásd 7. pont) |
| T11 | Release-tiltás, „a dokumentum önmagában nem engedélyez kódírást” | Helyes szándék, de a CFA4 folyamata szerint terv csak tulajdonosi jóváhagyás után indul (R1.1, R1.14a) | A szöveget a CFA4 folyamatához kell igazítani |
| T12 | `AmperiteAdapter` (Rust) belső HTTP klienssel és folyamatfelügyelővel | Van kész supervisor, de az a Magnitude ready-protokolljára van kötve (`MAGNITUDE_ICN_READY`) | Az Amperite supervisor külön crate vagy protokoll-bővítés; a `basalt serve --config` és a `basalt_config.json` indítási modelljéhez illesztve |
| T13 | Több-GPU módok (`peer`, `split`, `pool`) a közös szerződésben | A `RuntimeConfig`-ban és `DevicePreference`-ben nincs NVIDIA-specifikus több-GPU mező | Az első változat Single GPU. A több-GPU beállítás csak adapter-belső konfiguráció; a közös szerződést nem szabad NVIDIA-specifikus mezővel bővíteni |
| T14 | „A GPT/LLM API kompatibilis felület adapteren át használható” | A Magnitude adapter már `POST /v1/chat/completions`-t használ; az `ai-service`-nek nincs SSE-je | Az Amperite OpenAI/Anthropic felületét csak az adapter belső HTTP hívása használhatja; az `ai-service` SSE-t külön kell megtervezni |

---

## 3. Szabály- és döntésütközések

| ID | Szabály / döntés | Ütközés | Teendő |
|---|---|---|---|
| S1 | **R5.3** gyártósemlegesség | Az Amperite kizárólag NVIDIA `sm_86` és CUDA 13. Más kártyát elutasít. Nincs AMD/Intel út | CSAK opcionális gyorsító a Magnitude CPU/Vulkan profil mellett. Soha nem alapértelmezett, nem egyetlen út. Külön tulajdonosi döntés kell (lásd 10. pont) |
| S2 | **Magnitude D3** (első kiadás: CPU + Vulkan, CUDA nincs) | Az Amperite lényegében CUDA-profil | Nem lép a Magnitude helyébe. Külön provider, külön engedélyezéssel |
| S3 | **R5.4** nem-Rust komponens | C++/CUDA motor és Python segédeszközök | Csak szerkesztőfolyamaton kívül, külön folyamatként, Rust-interfész mögött. Az indoklás a tervben marad. A Python nem kerül az integrációs útba |
| S4 | **R3.1–R3.3** licenc | MIT főlicenc, de fork-lánc (Basalt → Adamant → Strata) és adaptált kernelek (`ggml/llama.cpp`, Infernix, NInfer, exllamav3, QTIP, MS, LoopCD). `THIRD_PARTY_LICENSES` audit kötelező | Teljes licenc- és SBOM-audit a rögzített commiton. Semmi nem kerül a CFA4 kódjába; csak rögzített hivatkozás és külső build |
| S5 | **R1.14 / R1.14a / R1.14b** | Egy projektnek egy tervfájlja van a `docs/plans/`-ben; előbb Markdown jóváhagyásra, utána PR; új projektet a tulajdonos hagy jóvá, és a `docs/plans/README.md` jegyzékbe kell venni | A v2.0 terv jóváhagyás után `docs/plans/CFA4-AMPERITE-INTEGRATION-001.md` néven kerül be, külön PR-ban, a gazda olvasztja be |
| S6 | **R5.12** human_only | Licenc-elfogadás és runtime engedélyezés emberi döntés | Az adapter és az `ai-service` nem kap licenc-elfogadó útvonalat. A `confirmExpert` és a GUI-gesztus marad |
| S7 | **R1.15** kihagyott fizikai tesztek | A1000, több-GPU, valós modell nélkül nem futó tesztek | Sor a `docs/development/deferred-physical-tests.md`-be |
| S8 | **R2.2–R2.5** soha ne omoljön össze | A terv `unsafe`-et nem kér, de a C++ motor crash-elhet | A Rust adapterben nincs `unwrap`/`expect`/`panic`/`unsafe`; a motor crash-e `EngineCrashed`, nem CFA4 crash |
| S9 | **R6.4** nagy bináris a repóban | Az Amperite bináris nagy | `packaging/amperite-version.env` commit + SHA-256 rögzítéssel; a bináris nem kerül a repóba |
| S10 | **R1.1 / R1.2** | A v1.0 terv „nem engedélyez kódírást”, de a fejlesztés csak jóváhagyott terv alapján indul | A v2.0 jóváhagyása az F0 indulását engedélyezi; minden eltérés STOP és új jóváhagyás |

---

# II. rész – Az igazított terv (v2.0)

**Verzió:** 2.0
**Állapot:** Jóváhagyásra kész. Kódot nem engedélyez a jóváhagyás előtt.
**Célprojekt:** új projekt `CFA4-AMPERITE-INTEGRATION-001` (a tulajdonos jegyzékbe vételével)
**Kapcsolódó projektek:** `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001`, `CFA4-AI-JOBS-001`, `CFA4-MODEL-MANAGER-001`
**Célplatform:** Ubuntu 26.04, Linux amd64
**Integrációs modell:** különálló C++/CUDA inference-folyamat, Rust adapter a `cfa4-ai-runtime-api` szerződés mögött

---

## 4. Igazított architektúra és interfész-leképezés

### 4.1 Rétegek

```text
┌──────────────────────────────────────────────────────────┐
│ CFA4-editor (Qt6, python/cfa4_qt/)                       │
│   csak engine parancson át: aiRuntime.*                  │
└────────────────────────────┬─────────────────────────────┘
                             │ cfa4-cli serve / engine
┌────────────────────────────▼─────────────────────────────┐
│ cfa4-ai-runtime-api (L2) – VÁLTOZATLAN szerződés         │
│   RuntimeProviderFactory / InferenceRuntime /            │
│   ModelRegistry / RuntimeError / állapotgépek            │
└────────────────────────────┬─────────────────────────────┘
                             │ trait
┌────────────────────────────▼─────────────────────────────┐
│ cfa4-amperite-adapter (L3) – ÚJ crate                    │
│   RuntimeProviderFactory + InferenceRuntime implementáció│
│   + Amperite-folyamat felügyelet (loopback, token)       │
│   + opcionális: cfa4-amperite-supervisor                 │
└────────────────────────────┬─────────────────────────────┘
                             │ loopback HTTP, privát token
┌────────────────────────────▼─────────────────────────────┐
│ Amperite folyamat (C++/CUDA, külön build)                │
│   bin/basalt serve --config basalt_config.json           │
└────────────────────────────┬─────────────────────────────┘
                             │
                  felhasználó által megadott .basalt fájlok
```

A többi provider változatlan: `cfa4-magnitude-adapter` (CPU/Vulkan) marad az alapértelmezett, gyártósemleges út. Az Amperite külön `RuntimeProviderFactory` provider.

### 4.2 Interfész-leképezés: mi lesz a v1.0 típusaiból

| v1.0 elem | Igazított megoldás |
|---|---|
| `BackendId`, `BackendVersion` | `RuntimeProviderFactory::provider_id() -> "amperite"`; `RuntimeVersion` (`cfa4_adapter_version`, `upstream_magnitude_revision` mező helyett a provider saját `build_profile`, `engine_abi`; az upstream commit a `packaging/amperite-version.env`-ből, nem a közös típus mezőjében) |
| `BackendAvailability`, `BackendHealth` | `RuntimeState` és `RuntimeHealth` (`state`, `version`, `active_jobs`, `resident_models`, `available_devices`, `warnings`); a „Blocked” a `RuntimeState::Disabled` vagy `Failed { code, message }`, illetve a provider `probe()` `incompatibilities` listája |
| `BackendCapabilities` | `RuntimeProviderFactory::supported_tasks()` és `ProviderProbe` (`available`, `version`, `backends`, `devices`, `incompatibilities`); a részletes képességek a `capability_tags`/`ModelManifest.runtime_compatibility` mezőkben; a UI csak bizonyított képességet hirdet |
| `MultiGpuMode` | Az első változatban nincs. Később csak az Amperite adapter belső konfigurációja; a közös szerződés nem változik |
| `ModelDescriptor`, `ModelLoadRequest`, `ModelSession` | `ModelManifest`, `ModelId`, `ModelStatus`; a betöltés `InferenceRuntime::load_model(model_id, device, cancel)`, a felszabadítás `unload_model` |
| `GenerationRequest`, `GenerationStream` | `InferenceRequest` (`task`: `TextGeneration`/`ChatCompletion`), `InferenceStream`; a záró esemény `InferenceChunk::Final` kötelező |
| `RequestId`, `cancel` | `JobId` és `cancel_job(&JobId)`; a kérés megszakítása `CancellationToken` |
| `AmperiteAdapterConfig` | A közös `RuntimeConfig` + provider-specifikus beállítások (indítási mód, `basalt_config.json` helye, kiválasztott eszköz) az adapter saját konfigurációjában; a `RuntimeConfig.validate()` szabályai érvényesek (`local_only = true`) |
| `BackendError` | `RuntimeError` és `retry_class()`. Az Amperite hibaüzeneteit ide kell leképezni: `NotInstalled` → `RuntimeUnavailable`, `StartupFailed` → `StartupFailed`, `UnsupportedHardware` → `DeviceUnavailable`, `UnsupportedModel` → `ModelIncompatible`, `ValidationBlocked` → `SecurityRejected`/`ModelIncompatible`, `ApiUnavailable` → `EngineCrashed`/`StartupFailed`, `AuthenticationFailed` → `SecurityRejected`, `ResourceExhausted` → `ResourceRejected`, `ModelLoadFailed` → `ModelIntegrity`/`ModelIncompatible`, `GenerationFailed` → `Internal`/`EngineCrashed`, `RequestCancelled` → `Cancelled`, `Timeout` → `Timeout`, `ProcessExited` → `EngineCrashed` |
| Saját állapotgépek | `RuntimeState`, `ModelState`, `JobState` ellenőrzött `transition()`-nel; új állapot nem kell |
| `GpuDevice`, `HostMemorySnapshot`, `ResourceSnapshot` | `DeviceDescriptor` (`backend: BackendKind::Cuda`, `total_memory_bytes`, `available_memory_bytes`, `capability_tags`). A host RAM és a pinned memory a folyamat környezetének ellenőrzése, nem közös szerződés-mező |
| `GpuArchitecture` | `capability_tags` (pl. `sm_86`, `ampere`, `cuda`); nincs új közös enum |

### 4.3 Új kód helye

- **`CFA4-AI_modules/crates/amperite-adapter`** (L3): `RuntimeProviderFactory` és `InferenceRuntime` implementáció. Tiszta Rust, nincs `unsafe`. Loopback HTTP a saját folyamatához, privát token, időkorlátok, korlátos olvasás.
- **Folyamatfelügyelet:** vagy külön `cfa4-amperite-supervisor`, vagy a supervisor protokolljának általánosítása. Az Amperite indítása eltér: `basalt serve --config <basalt_config.json>`, saját ready-jelzés. A Magnitude `MAGNITUDE_ICN_READY` protokollját nem szabad ráerőltetni. A döntés F0/F1 feladata.
- **`packaging/amperite-version.env`:** commit, git tree, archívum SHA-256, upstream tag, build toolchain, binary SHA-256. A motorbináris nem kerül a repóba (R6.4).
- **`cfa4-ai-models` / `cfa4-ai-model-registry`:** `.basalt` formátum felismerése és import-döntés (F3). Átnevezés és konverzió tilos. Modellfájl csak felhasználói helyi fájl lehet (`user_installed = true`, SHA-256, licenc-elfogadás).
- **`CFA4-editor/crates/engine/src/ai_runtime.rs`:** a meglévő `aiRuntime.*` parancsok kiterjesztése provider-választással; a GUI csak ezeken át érheti el.
- **Nem változik:** `cfa4-ai-runtime-api` közös szerződése (kivéve, ha egy általános, provider-semleges javítás közösen indokolt – az külön döntés), `cfa4-ai-store` PostgreSQL sémája (az `ai.*` táblák maradnak), a Magnitude adapter.

### 4.4 Biztonsági és folyamatelvek (az eredeti tervből, igazítva)

- Bind csak `127.0.0.1` (vagy `::1`). LAN/`0.0.0.0` nem cél.
- Véletlen port, privát token környezeti változóban, soha nem parancssorban és nem naplóban (`Debug`/`Display` maszkolva).
- Argumentumlista-alapú indítás, tiszta környezet, saját folyamatcsoport, nem root, kontrollált munkakönyvtár.
- Indítási és leállítási időkorlát; letiltás után kontrollált kilépés; kemény kill csak végső lépés. Automatikus újraindítás csak korlátozott próbával; ismétlődő crash/OOM után `Failed` vagy `Disabled`, nem végtelen ciklus.
- Csak felhasználó által választott modellútvonal; path traversal és symlink kezelés; fájlméret és szabad tárhely ellenőrzése; nincs automatikus letöltés, telepítés, frissítés.
- A diagnosztika adatminimalizált: nincs teljes prompt, generált tartalom, token vagy felesleges teljes útvonal a naplóban.

---

## 5. Igazított folyamatéletciklus

A `RuntimeState` meglévő átmeneteit használja (nem ír felül):

1. `NotInstalled` → `Disabled`: a backend felderítése. A bináris csak a `CFA4_AMPERITE_INSTALLATION` (vagy hasonló) környezeti változón és felhasználói jóváhagyáson át található meg, a `CFA4_AI_SERVICE` / `CFA4_MAGNITUDE_INSTALLATION` mintájára.
2. `Disabled` → `Starting`: kifejezett engedélyezés (`enabled = true`, `confirmExpert`).
3. `Starting`: preflight ellenőrzések: bináris és hash, upstream commit, GPU és driver (mérve), `sm_86` compute capability, `.basalt` modell létezése és licence, szabad VRAM/RAM becslés, port és token. Bármely kötelező feltétel hibája → `Failed`.
4. `Starting` → `Ready`: health és protokoll ellenőrzés után.
5. `Ready` ↔ `Degraded`: átmeneti hiba, pl. lassú expert-cache; a `warnings` és a `RuntimeHealth` mutatja.
6. `Ready`/`Degraded` → `Stopping` → `Stopped`: új kérés tiltása, futó kérések lezárása vagy megszakítása, modellek kiürítése, szabályos leállítás, a folyamat és a GPU-erőforrások felszabadulásának ellenőrzése.
7. `Failed` → `Starting`: csak kézi javítás/újrapróba után, soha nem automatikus hurok.

A modell életciklusa a meglévő `ModelState` szerint: `Registered` → `Assessing` → (`Incompatible`, `ResourceInsufficient`, `LicensePending`, `Ready`) → `Loading` → `Resident` → `Evicting` → `Ready`. Inference csak `Resident` állapotban. A `.basalt` modell a `runtime_compatibility` mezőben jelzi, hogy az Amperite provider támogatja-e.

---

## 6. Igazított fázisterv (F0–F7)

Minden fázis a Magnitude-terv mintájára egy vagy több kis PR, egy téma/PR, friss `main`-ből, Ready for review. A fázisok nem vonhatók össze nyitott BLOCKER mellett. Minden állítás bizonyítékhoz kötött; a hiányzó teszt nem `PASS`.

| Fázis | Munka | Kimenet | GO-kapu |
|---|---|---|---|
| **F0** | Forrás-, licenc- és SBOM-audit: rögzített commit, fork-lánc és `THIRD_PARTY_LICENSES`, CUDA 13/GCC 13+/CMake/Python követelmények, upstream validációs hiányok ellenőrzése a commiton, `packaging/amperite-version.env` tervezése | Auditjelentés, SBOM-terv, nyitott BLOCKER lista | Nincs tisztázatlan licenc vagy függőségi blocker; a commit és a buildkörnyezet rögzíthető |
| **F1** | Izolált build és smoke: külön munkakönyvtár, buildlogok, GPU/driver felismerés mérése, valós `.basalt` modell (a tulajdonos adja) minimális betöltése, API health, rövid inference | Reprodukálható buildjegyzőkönyv, smoke-jelentés | A4000-en ismételhető build és smoke PASS; ha nincs helyi modell, a smoke `Blocked` és a többi teszt fake szolgáltatással fut |
| **F2** | `cfa4-amperite-adapter` váz + supervisor döntés: `RuntimeProviderFactory` (`probe`, `create`) és `InferenceRuntime` (`start`, `health`, `enumerate_devices`, `shutdown`) a meglévő trait-ekre; tokennel védett loopback | Adapter-tesztek fake szolgáltatással; valódi szolgáltatáson `probe`/`start`/`health`/`shutdown` | Lifecycle teszt PASS; localhost-only és token-ellenőrzés tesztelve; nincs `unsafe`, nincs pánik |
| **F3** | Modell-út: `.basalt` felismerése az `ai-models`-ben; `load_model`/`unload_model` a `LocalModelRegistry` belépési kapujával (SHA-256, licenc, becslés); valós betöltés A4000-en | Modell-állapotgép tesztek; betöltési jelentés | Integritás- és licenc-tiltás tesztelve; nincs automatikus letöltés (teszttel); valós betöltés a tulajdonos modelljével |
| **F4** | Inference: `submit`, `submit_stream`, `cancel_job`; OpenAI/Anthropic végpontok adapter-belső leképezése; stream záró `Final` eseménnyel; megszakítás és deadline | Integrációs tesztek fake és valós szolgáltatással | Cancel, timeout és záró esemény nélküli stream hibaként kezelve; képesség csak bizonyíték után `Available` |
| **F5** | Minőségi és numerikus kapuk: kernelparitás, PPL/KLD a használt modellekhez, determinisztikus tesztprofil, teljes modell memcheck, hosszú prompt és scratch allocation, expert-cache hatás | Tesztjelentések | Minden alkalmazott BLOCKER lezárva; különben a modell/mód tiltott |
| **F6** | Editor-integráció: `aiRuntime.*` parancsok provider-választással, Qt6 státusz a meglévő panelen, `Experimental` jelölés, fallback a Magnitude/CPU útra | Integrációs tesztjelentés | Fallback nem csendes (`device_requested`/`device_used`); a GUI csak parancson át ér el runtime-ot; a Magnitude-út regressziója PASS |
| **F7** | Tartós működés: legalább 24 órás terhelés, ismételt modellváltás, crash és újraindítás, a CFA4 bezárása/újraindítása, GPU-erőforrások visszanyerése, más backenddel végzett regresszió | Release gate jelentés | Nincs reprodukálható OOM, memóriaszivárgás vagy kontrollálatlan restart |

**A1000:** külön fázis nincs. Az F1 hardverfelismerése és az upstream `sm_86` lista alapján az A1000 alapértelmezésben `UNSUPPORTED`. Ha a tulajdonos külön kéri, akkor saját validációt kap (kisebb VRAM, fallback útvonalak, memcheck). Az A1000 sikertelensége nem blokkolja az A4000 Single GPU profilt.

**Több-GPU (peer/split/pool):** az első változat kizárólag Single GPU az A4000-en. A több-GPU módok kísérletiek, külön feature-kaput és külön bizonyítékot kérnek (peer access, PCIe topológia, eltérő VRAM, hiba/kiesés, minőség, felszabadítás). Egy mód PASS-a nem igazolja a többit. A sikertelen módot a UI nem kínálja fel. A két kártya 16 + 8 GB memóriája nem egyesíthető 24 GB VRAM-má.

**Benchmark-protokoll:** a v1.0 16. pontja változatlanul érvényes. Minden mérés rögzíti az upstream commitot, adapter-verziót, GPU-t és driver-t, CUDA-t, CPU-t és RAM-ot, modellt és hash-t, kvantálást, prompt- és output-méretet, kontextust, párhuzamosságot, cache-policyt, multi-GPU módot, hőmérsékletet és ismétlésszámot. A projekt README-beli RTX 3090-es számait (Qwen4-35B-A3B 205–272 tok/s, Inkling 2 Mini 115–289 tok/s, Qwen3.8-Flash-Next 54–148 tok/s, Hy4-flash 46–81 tok/s) **nem szabad** elfogadási kritériumként használni. Összehasonlítani ugyanazon a gépen, ugyanazzal a modellel és lehetőleg azonos kvantálással kell a Magnitude CPU/Vulkan úttal.

**Fallback:** a v1.0 17. pontja igazodik a meglévő `retry_class()`-hoz: automatikus újrapróbálás csak `Timeout`/`DeviceUnavailable` és csak idempotens kérésnél; crash csak Job Manager policy szerint. Fallback nem változtat csendben modellazonosságot; a felhasználó látja, ha más backend vagy modell fut; nem kompatibilis kvantálásra nem vált; média-workflow-ban nem okoz adatvesztést; a sikertelen backend nem tartja vissza a GPU-t.

---

## 7. Kapcsolók és alapértelmezések (a flag-lista leképezése)

A v1.0 flag-listája helyett a CFA4 meglévő mintája:

| v1.0 flag | Igazított megoldás |
|---|---|
| `amperite_backend_enabled` | `RuntimeConfig.enabled = false` alapérték; a provider csak a `allowed_backends` listában szerepelhet, ha a felhasználó engedélyezte. `confirmExpert` a GUI-ban |
| `amperite_a4000_profile_enabled` | A hardverprofil-engedélyezés a provider `probe()` `incompatibilities` listájából és a rögzített validációs profilból; addig a képesség `Experimental` |
| `amperite_a1000_profile_enabled` | Alapérték: `UNSUPPORTED`; külön tulajdonosi validáció után engedélyezhető |
| `amperite_peer/split/pool_mode_enabled` | Kísérleti; külön mód-bizonyíték után engedélyezett. Alapérték: Single GPU |
| `amperite_experimental_models_enabled` | A modell `runtime_compatibility` mezője és a `ModelState` (`Incompatible`/`Ready`) dönt; modell-szintű lista |

Minden alapérték „kikapcsolva”, amíg a hozzá tartozó tesztkapu és jóváhagyás nincs lezárva.

---

## 8. UI/UX

- A Qt6 felület a `CFA4-editor` `python/cfa4_qt/` mappájában van. A GUI **soha** nem beszél HTTP-t közvetlenül; mindent az `aiRuntime.*` engine parancsokon át ér el.
- A meglévő runtime-státusz panel bővül: Amperite mint opcionális provider, állapot (`NotInstalled`, `Disabled`, `Ready`, `Degraded`, `Failed`), verzió és upstream commit, validált GPU-k, nem validált GPU-k egyértelmű figyelmeztetéssel, aktív modell rövidített útvonala, kiválasztott GPU, VRAM/RAM állapot, futó kérések, hiba és diagnosztikai azonosító.
- A felület nem mutathat zöld „támogatott” státuszt pusztán azért, mert a GPU compute capability-je `sm_86`. A státuszt a konkrét build, eszköz és validációs profil eredménye adja. Kísérleti állapotban `Experimental` jelölés.
- Minden új felirat az `i18n/<nyelv>.tsv` katalógusba kerül (R5.8). Engedélyezés és licenc-elfogadás emberi gesztus (R5.12).

---

## 9. Elfogadási kritériumok és kockázatok

### 9.1 Elfogadási kritériumok (a v1.0 21. pontja, igazítva)

**A. Forrás és megfelelőség**
- [ ] Rögzített upstream commit és build hash (`packaging/amperite-version.env`).
- [ ] MIT és teljes third-party licencellenőrzés lezárva (fork-lánc, adaptált kernelek).
- [ ] SBOM rendelkezésre áll.
- [ ] Nincs tisztázatlan kritikus függőségi vagy biztonsági blocker.

**B. Build és hardver**
- [ ] Reprodukálható Linux amd64 build, vagy a nem reprodukálható build mérése dokumentálva (a Magnitude mintájához hasonlóan).
- [ ] RTX A4000 Single GPU smoke PASS (valós modell, tulajdonosi fájl).
- [ ] A4000 tartós teszt PASS.
- [ ] A1000 külön minősítve: PASS vagy explicit `UNSUPPORTED`.
- [ ] Több-GPU módok külön-külön minősítve, vagy tiltva.

**C. Minőség és stabilitás**
- [ ] Szükséges kernelparitás tesztek PASS.
- [ ] Alkalmazott modellek numerikus minőségi tesztje PASS.
- [ ] Teljes modell memcheck lezárva.
- [ ] Hosszú prompt és scratch allocation vizsgálat PASS.
- [ ] Nincs reprodukálható kontrollálatlan OOM vagy memóriaszivárgás.
- [ ] Restart, cancel és unload/reload tesztek PASS.

**D. Adapter és CFA4**
- [ ] `RuntimeProviderFactory` és `InferenceRuntime` implementáció a meglévő trait-ekre; nincs párhuzamos szerződés.
- [ ] `RuntimeState`/`ModelState`/`JobState` átmenetek ellenőrzöttek.
- [ ] Streaming (`InferenceChunk::Final` kötelező) és `cancel_job` PASS.
- [ ] Health, timeout és `retry_class()` szerinti újrapróbálás PASS.
- [ ] Fallback a Magnitude CPU/Vulkan útra PASS, nem csendes.
- [ ] A UI helyesen mutatja a validációs státuszt (`aiRuntime.*` parancson át).
- [ ] A meglévő Magnitude-út regressziós tesztje PASS.

**E. Biztonság és policy**
- [ ] Localhost-only működés PASS.
- [ ] Token maszkolás és hitelesítés PASS.
- [ ] Nincs root futtatás, nincs `unsafe` a CFA4 adapterben.
- [ ] Nincs automatikus modellletöltés/telepítés.
- [ ] Folyamat- és erőforrásfelügyelet PASS.
- [ ] Diagnosztika adatminimalizálása PASS.

Egyetlen kötelező BLOCKER vagy hiányzó bizonyíték esetén az integráció nem release-ready.

### 9.2 Kockázatok

| ID | Kockázat | Súlyosság | Kezelés |
|---|---|---|---|
| R-01 | Hiányos Ampere kernel/minőségi validáció | Kritikus | Release BLOCKER, F5 kapuk |
| R-02 | RTX A1000 támogatás nem igazolt | Magas | Alapból `UNSUPPORTED`, külön validáció |
| R-03 | Heterogén multi-GPU instabilitás | Magas | Single GPU alapértelmezés, módonkénti gate |
| R-04 | VRAM/RAM tiering késleltetés-ingadozása | Közepes | Telemetria, terhelési teszt, fallback |
| R-05 | Adaptív expert cache minőségi eltérése | Magas | Determinisztikus tesztprofil, PPL/KLD |
| R-06 | Upstream gyors változása | Magas | Commit pinning, verziózott frissítés |
| R-07 | API-kompatibilitás részleges | Közepes | Képességenkénti szerződésteszt |
| R-08 | CUDA/build környezet eltérése | Magas | Rögzített buildkörnyezet, külön build |
| R-09 | Harmadik fél licencprobléma | Kritikus | F0 SBOM és licencaudit |
| R-10 | Backend külső hálózatra bindol | Kritikus | Localhost-only policy és ellenőrzés |
| R-11 | NVIDIA-only út ütközik az R5.3-mal | Magas | Csak opcionális gyorsító a gyártósemleges CPU/Vulkan út mellett; tulajdonosi döntés |
| R-12 | A `.basalt` formátum nem ismert a modellkezelőben | Közepes | F3 formátumfelismerés, átnevezés nélkül |

---

## 10. Nyitott tulajdonosi döntések

| # | Döntés | Javaslat |
|---|---|---|
| D1 | Új projekt `CFA4-AMPERITE-INTEGRATION-001` a `docs/plans/` jegyzékben | Jóváhagyás és jegyzékbe vétel (R1.14b) |
| D2 | NVIDIA-only provider az R5.3 alatt | Elfogadható **csak** opcionális, alapból kikapcsolt gyorsítóként a Magnitude CPU/Vulkan út mellett; nem alapértelmezett |
| D3 | RTX A1000 | Kihagyás; `UNSUPPORTED`. Külön validáció csak külön kérésre |
| D4 | Több-GPU módok | Az első változatból kimaradnak; későbbi kísérleti fázis külön engedéllyel |
| D5 | Upstream licenc-SBOM audit és build | Az F0 elindítható; a tulajdonos adja meg a helyi `.basalt` modellt az F1 smoke-hoz |
| D6 | Az Amperite folyamatfelügyelete | Külön `cfa4-amperite-supervisor` vagy a supervisor protokoll-bővítése; az F2-ben eldöntendő |

---

## 11. Javasolt következő lépés

1. A tulajdonos jóváhagyja a v2.0 tervet és a 10. pont döntéseit.
2. A terv a CFA4 folyamata szerint `docs/plans/CFA4-AMPERITE-INTEGRATION-001.md` néven kerül a `CFA4-AI_modules` és a `CFA4-editor` repóba (a `CFA4-AI-JOBS-001` példány-mintája szerint), a `docs/plans/README.md` jegyzékbe vételével, külön PR-ban. A `main`-be a beolvasztási gazda olvaszt (R1.7).
3. Ezután indul az F0 audit. Az F0 eredménye külön döntés az F1 buildről.

---

## 12. Ellenőrzött és nem ellenőrzött pontok

**Ellenőrizve ebben a körben (fájl + commit):**

- `CFA4-AI_modules/crates/ai-runtime-api/src/{traits.rs, types.rs, error.rs, state.rs}` — trait-ek, típusok, `RuntimeError`, `RuntimeState`/`ModelState`/`JobState`;
- `CFA4-AI_modules/crates/ai-service/src/api.rs` — 11 útvonal, token, nincs licenc-elfogadó útvonal;
- `CFA4-AI_modules/crates/ai-model-registry/README.md`, `crates/ai-models/README.md`, `crates/ai-models/src/format.rs` (`ModelFormat`, `.basalt` hiányzik);
- `CFA4-AI_modules/crates/magnitude-adapter/README.md`, `crates/runtime-supervisor/README.md`, `packaging/magnitude-version.env`;
- `CFA4-AI_modules/crates/ai-jobs/README.md`, `docs/plans/CFA4-AI-JOBS-001.md` (1–40. sor);
- `CFA4-AI_modules/docs/plans/CFA4-MAGNITUDE-RUNTIME-ADOPTION-001-FINAL-1.0.md` és `…-TELJES-VEGREHAJTASI-TERV.md` (D1–D4);
- `CFA4-AI_modules/docs/development/reference-machine.md`, `AGENTS.md`, `docs/rules/platform.md`;
- `CFA4-editor/crates/engine/src/ai_runtime.rs` (`aiRuntime.status/start/stop`);
- `CFA4-editor/docs/plans/README.md` (projektjegyzék);
- git fej: `CFA4-AI_modules` @ `401ffb7`, `CFA4-editor` @ `1aa38a0d`;
- upstream `https://github.com/Artiik373/amperite` README: MIT, `sm_86` (RTX 3060–3090 Ti, A2000–A6000), CUDA 13, CMake 3.25+, GCC 13+, Python 3.12+, AVX2, `.basalt`, OpenAI + Anthropic API, RTX 3090 benchmarkok.

**Nem ellenőrizve:**

- Az upstream validációs állítások commit-pontosan (`docs/precision/ampere.md`, adaptív tier, több-GPU, memcheck hiányok) — csak a kapott terv szövege és a README alapján szerepelnek; F0 feladat.
- A 615.71.09 driver és a kártyák VRAM-mérete — mérés kell.
- Helyi `.basalt` modell és valódi A4000/A1000 futás ebben a körben nem történt.
- A teljes `docs/` átfésülése Amperite-hivatkozásokra (a repókban nincs találat a névre).

**Ez a dokumentum nem módosít kódot, nem hoz létre branchet, nem commitol és nem pushol.**

# ADR 0022 – `cfa4-audiocpp-adapter` és `cfa4-audio-runtime-worker` (D1, D2)

**Állapot:** ELFOGADVA a tulajdonos által jóváhagyott `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1 (D1–D10 + U1–U8) alapján; F1/F2 engedélyezve 2026-12-22.
**Terv:** `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1, D1, D2, R8.1–R8.2.
**Alap:** ADR 0001 (FFI-kivétel), ADR 0008 (AI-réteg, külön worker), ADR 0021 (további C/C++ könyvtár csak saját ADR-rel).
**Szám:** a következő szabad az AI_modules `docs/adr` mappájában (0021 után).

## 1. Döntés

1. **Két-repós határ (D1).** Az `audio.cpp` adapter, a TTS/STT/VAD/align/Voice Design/SFX motorillesztés és az `ai-runtime-api` audio-bővítése a `CFA4-AI_modules` repóban él. A DSP, idővonal, mixer és Qt6 a `CFA4-editor` dolga; ez a PR azokat nem érinti.
2. **Elkülönített worker (D2).** A C ABI **csak** a `cfa4-audio-runtime-worker` folyamatban hívható. A Qt6 GUI, a szerkesztőmotor és a `cfa4-audiocpp-adapter` nem tölt be `libaudiocpp`-t. Folyamaton belüli C ABI mód ebben a fázisban tilos.
3. **Crate-ek.**
   - `crates/audiocpp-adapter` (`cfa4-audiocpp-adapter`, L3): `InferenceRuntime` megvalósítás, JSON-lines IPC, SHM PCM, hardverpadló, mock út. Nincs `unsafe`.
   - `crates/audio-runtime-worker` (`cfa4-audio-runtime-worker`, L4): tartós session, mock backend, opcionális dinamikus `libaudiocpp` betöltés. `unsafe` csak a `sys` modulban (Semgrep kivétel, mint `libobs::sys`).
4. **Pin.** Upstream: `0xShug0/audio.cpp` release **v0.9.9**, commit `488cdc6f4b2e16ce01f000c5d93e717e70c0ff76`, Apache-2.0. `main` tilos. Rögzítés: `packaging/audiocpp-version.env`. A könyvtár **nincs** a repóban, nincs automatikus letöltés (R4.7).
5. **ABI a pinelt kiadásban.** A v0.9.9 `include/audiocpp.h` makrói: `AUDIOCPP_ABI_VERSION_*` = **0.7.0**. A mesterterv/F0 „ABI 0.8.0” mondata a pinelt fejlécen **nem** igazolódott. A worker a betöltéskor `audiocpp_abi_version()` major = 0 és minor ≥ 7 feltételt ellenőriz; eltérő major azonnali tiltás. `audiocpp_cancel_session` a v0.9.9-ben **nincs** (nyitott upstream PR); a CFA4 cancel ezért worker-szintű: kooperatív mock cancel, majd a gyerekfolyamat leállítása.
6. **SHM.** A speech-worker mintája: `/dev/shm/cfa4-ai-<név>`, formátum `pcm-f32` little-endian, **interleaved** (az `audio.cpp` C API ezt várja). Mellé meta: mintavétel és csatornaszám (D8/U7: alapértelmezett 48 kHz, a 44,1/88,2/96/176,4 kHz utak megmaradnak). A név csak `[A-Za-z0-9_-]`.
7. **Tartós session.** A worker a betöltött modellt és a sessiont a folyamat élettartamáig tartja; CLI-per-request tilos.
8. **Zéró modell a csomagban.** Bundled Silero vagy bármely súly TILOS (R4.7). A worker csak a felhasználó által megadott, már létező helyi útvonalat tölti.

## 2. Határok

| Réteg | Mit tehet | Mit nem |
|---|---|---|
| `cfa4-ai-runtime-api` | audio `InferenceTask` + `CapabilityDescriptor` + `BackendKind::Rocm` | FFI, worker, modell |
| `cfa4-audiocpp-adapter` | worker indítás, IPC, SHM, `InferenceRuntime` | `libaudiocpp` betöltés |
| `cfa4-audio-runtime-worker` | mock vagy natív backend, session, cancel, SHM | hálózat, modellletöltés, GUI |
| editor / Qt6 | későbbi fogyasztó | ebben a PR-ben nincs változás |

## 3. Következmények

- Natív segfault a workerben marad; a szülő `EngineCrashed`-et kap.
- Élő Ubuntu 26.04 `audio.cpp` build továbbra is `NOT VERIFIED` (E-04); a mock és a hamis `libaudiocpp` ABI-próba hálózat és modell nélkül fut.
- A Magnitude-specifikus `cfa4-runtime-supervisor` általános audio-child felügyelete F3; F2-ben az adapter saját, process-groupos gyereket indít, ugyanazzal a crash-izolációs szerződéssel.

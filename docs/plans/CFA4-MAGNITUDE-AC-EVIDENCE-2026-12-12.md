# CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 – AC-01–AC-15 bizonyíték-állapot (2026-12-12)

Jóváhagyva (tulajdonos, 2026-12-12), változatlan tartalommal. A státusz csak mért bizonyítékból: Not Started / In Progress / Verified / Blocked. **Összkép: a GO feltétele (AC-01–AC-15 teljesül) NEM teljesül**; „production-ready” állítás nincs.

| AC | Státusz | Bizonyíték, hiány |
|---|---|---|
| AC-01 Runtime ownership | **In Progress** | Rögzített commit/tree/archive-hash, build-szkript (PR #125/#156), de a build **nem reprodukálható** (mérve kétszer, két könyvtárban és azonos könyvtárban is); a kiadott bináris hash-ét kell rögzíteni (`CFA4_MAGNITUDE_BINARY_SHA256`, még üres). |
| AC-02 API contract | **In Progress** | `ai-runtime-api` (típusok, állapotgépek, mock szerződésteszt), adapter életciklus/health/eszközlista **valós szolgáltatáson Verified**; submit/stream/cancel/deadline **csak fake szolgáltatással**; `load_model`/`unload_model` nincs implementálva. |
| AC-03 Model integrity | **In Progress** | `ai-model-registry` tesztek (hiányzó fájl, méret/hash eltérés, licenc függőben, csak `user_installed`); a tiltás a betöltési úton még nincs bekötve (nincs load). |
| AC-04 Local-first | **In Progress** | Nincs letöltő kódút, a gyerek környezete tiszta; a valós szolgáltatás hálózat nélkül (csak loopback névtér) fut. Offline inference és „nincs telemetria” bizonyítása modell és kimenő-forgalom-teszt nélkül nincs. |
| AC-05 Runtime lifecycle | **In Progress** | start/ready/stop/timeout/kill tesztelt (supervisor 8 teszt, valós bináris), `Failed` állapot kilépéskor; crash recovery (újraindítás) nincs. |
| AC-06 Job management | **Not Started** | Job Manager-integráció, prioritás, retry, admission még nincs. |
| AC-07 Resource handling | **Not Started** | Csak méret-alapú `Heuristic` becslés; admission és OOM-védelem nincs. |
| AC-08 Device routing | **Blocked** | Nincs GPU a környezetben; a CPU eszköz listázása Verified, a routing/fallback-metaadat nincs. Fizikai teszt sor a `deferred-physical-tests.md`-be még felveendő. |
| AC-09 Workflow integration | **Not Started** | AI Video/Audio Tools és Media Intelligence bekötés nincs. |
| AC-10 Security | **In Progress** | F7 jelentés (#172), robusztussági tesztek (#174); nyitott: kimenő forgalom kikényszerítése, fuzzer, S0–S7 aláírás, az upstream lockfile 7–13 RustSec figyelmeztetése. |
| AC-11 License/supply chain | **In Progress** | `cargo deny` zöld a CFA4 workspace-en, SBOM a négy új crate-re, upstream SBOM/licenc a F0 jelentésben; NVRTC/CUDA terjesztése nem tisztázott (nincs CUDA az első kiadásban), 7 nyitott advisory. |
| AC-12 Test quality | **In Progress** | Unit/contract/integration/robusztussági tesztek zöldek; modell- és hardverfüggő tesztek **Blocked**; a teljes tesztjelentés (commit, build, modell, hardver) nem készült el. |
| AC-13 Optionality and rollback | **Not Started** | A motor külön folyamat/csomag, de nincs feature/package flag és rollback-leírás. |
| AC-14 User control | **In Progress** | Local AI ▸ Inference Runtime oldal csak olvasható (CFA4-editor #633); a kapcsoló szándékosan letiltva, modellregisztráció/licenc/backend/erőforrás/ütemezés/diagnosztika-export UI nincs. |
| AC-15 No false readiness | **Verified (a meglévő felületre)** | A felület csak `Experimental, not verified` / `Not available` szöveget használ, `Available` állítás nincs; a teszt ellenőrzi. |

## Következő lépések (logikus sorrend)

1. Engine-parancsok a runtime indításához/leállításához/állapotához, majd az UI-kapcsoló bekötése (AC-14, AC-05).
2. `load_model`/`unload_model` és a modell-kapu bekötése (AC-03) – valós modell nélkül csak mock/szerződésteszttel, a valós rész Blocked.
3. Job Manager-integráció, admission, retry (AC-06, AC-07).
4. Kimenő forgalom kikényszerítése és fuzzer (AC-10); kiadott bináris hash-ének rögzítése (AC-01).
5. Feature-flag és rollback-leírás (AC-13); végső tesztjelentés (AC-12).
6. Hardverfüggő (Vulkan, valós modell) tesztek: Blocked, sor a `deferred-physical-tests.md`-ben.

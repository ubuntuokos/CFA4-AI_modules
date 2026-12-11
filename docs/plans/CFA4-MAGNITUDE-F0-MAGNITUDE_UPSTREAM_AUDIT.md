# MAGNITUDE_UPSTREAM_AUDIT (F0)

**Terv:** CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 FINAL 1.0 · **Fázis:** F0 · **Állapot:** In Progress (jóváhagyásra, PR-ban nem szerepel, AGENTS.md R1.14a)
**Készült:** 2026-12-11 · **CFA4 alap:** `CFA4-AI_modules` main `f03b2b21`

## 1. Rögzített upstream snapshot

| Mező | Érték |
|---|---|
| Tároló | `https://github.com/magnitudedev/magnitude` (csak olvasva, nem módosítva) |
| Commit | `4df9fb680431bff13e954a5ccfa5dddc2f5b8a7c` (2026-12-10T23:12:30-08:00, „Version Packages (#477)”) |
| Legközelebbi címke | `@magnitudedev/cli@0.3.26` |
| Licenc | Apache-2.0 (`LICENSE`; a Rust workspace `license = "Apache-2.0"`, mind a 75 saját crate) |
| Rust-toolchain | `1.91.1` (`rust-toolchain.toml`); a CFA4 `1.97.1` – a kettő nem azonos |
| Rust-forrás | `inference/`: 1 415 529 sor `.rs`, 92 MB; 75 workspace-crate, 605 `Cargo.lock`-csomag (530 crates.io, 0 git-függőség) |

A klón sekély (`--depth 1`); a rögzítés a commit-hash. A `native/llama-cpp-rs` könyvtár üres (nincs a snapshotban).

## 2. Szerkezet (forrás: `inference/README.md`, `docs/overview.md`)

- `engine/`: újrahasználható motor: modellcsaládok (`engine/families/*`: qwen, qwen35, qwen4exp, gemma4, llama, lfm2, nemotron_h, deepseek41, glm5next, inkling2, ergo, muse_glimmer, dflash), ütemező (`scheduler`), batching, állapot (`state`), generálás (`generation`), nyelvtan (`grammar`), sablonok (`templates`, llama.cpp-ból vett MIT natív rész), `serving` (HTTP-protokollok), `cli`.
- `seismic/`: saját numerikus fordító és futtatókörnyezet; háttér: `backends/{cpu,cuda,vulkan,metal}`.
- `service/`: HTTP-szolgáltatás (`magnitude-inference` bináris, `service/server`), szerződések, modellleltár és letöltés (`service/models`), értékelés (assessment), worker-felügyelet (`worker_process.rs`).
- `catalog/`, `conversion/`, `evaluation/`: katalógus, átalakítás, mérőeszközök (nem futtatókörnyezet).
- A fő felület a HTTP (`/v1/chat/completions`, `/anthropic/v1/messages`, `/api/v1/...`), a motor beágyazható könyvtárként is (`docs/distribution.md`: „Engine library … independent of HTTP”).

## 3. Platform és build (S0)

- Linux x64 támogatott (CPU; CUDA cc ≥ 8.0, driver ≥ R525; Vulkan 1.3). `docs/compatibility.md`.
- `target_os` ágak: macos 490, linux 267, windows 41, android 2, ios 2 előfordulás. A Metal/macOS/Windows kód **nem kerül** CFA4-be; a CFA4-nek csak a Linux/CPU/Vulkan/CUDA profil kell.
- Build-eszköz: Cargo; az upstream release-folyamat Bun/TypeScript (`bun icn:build`), ezt a CFA4 **nem használja**: csak a Rust `magnitude-service-server` csomag épül.
- Reprodukálhatóság: lásd a 8. pontot (build-kísérlet).

## 4. Biztonsági / hálózati megállapítások (S1–S5)

| # | Megállapítás | Forrás | Hatás a CFA4-re |
|---|---|---|---|
| A1 | Szerver alapértelmezett bind: `127.0.0.1:8080` | `service/server/src/main.rs:51` | Megfelel az S4-nek; a CFA4 a portot és a bind-et maga adja meg, `0.0.0.0` tiltott |
| A2 | Hitelesítés: `Authorization: Bearer <capability>`, **csak ha** `--auth-token` meg van adva; a `/health` védetlen | `service/api/src/lib.rs:289–297, 380–395` | A CFA4 felügyelője **mindig** véletlen tokent ad; token nélküli indítás tiltott |
| A3 | Modelllétrehozás/-letöltés HuggingFace-ről (`hf.co`, `huggingface.co`) a `service/models` crate-ben (`download*.rs`, `hugging_face.rs`, `upstream_updates.rs`, `/api/v1/explore`, candidate/inspect végpontok) | `service/models/src/*` | **Ütközik** a „nincs automatikus letöltés” szabállyal (AC-04, S3). A CFA4-nek vagy ki kell hagynia ezeket az útvonalakat (feature/patch), vagy hálózat nélküli (netns/seccomp) futtatnia; ezt F2-ben igazolni kell |
| A4 | Telemetria: opt-in OTLP, alapértelmezett végpont `http://127.0.0.1:27686`, env: `MAGNITUDE_OTEL`, `MAGNITUDE_OTEL_ENDPOINT`, `OTEL_EXPORTER_OTLP_*` | `service/server/src/telemetry.rs` | Nem külső host, de a CFA4 a környezetet törli (`env_clear`), és az exportot letiltja |
| A5 | `unsafe`: 4 103 előfordulás (főleg `engine/kernels/kernels/cpu`, `seismic/native-cpu`, backendek) | `grep unsafe` | R2.3 szerint `unsafe` csak `crates/platform`-ban lehet → az upstream **nem** épülhet a CFA4 workspace-be; csak külön folyamatként (R5.4) |
| A6 | Szülőfolyamat-figyelés (`parent_control.rs`, `MAGNITUDE_ICN_PARENT_PID`): a gyermek kilép, ha a szülő eltűnik | `service/server/src/parent_control.rs` | Hasznos az S6 „runaway worker” kapuhoz; F2-ben tesztelni |
| A7 | Kötelező CUDA-NVRTC 12.9 csomagolás (vendor-runtime) | `docs/compatibility.md` | Újraterjeszthetőség külön vizsgálandó (L-3), CUDA csak Vulkan/CPU mellett (R5.3) |

Biztonsági tanácsadók (RustSec): **nem futtattam** `cargo audit`-ot ebben a környezetben (az eszköz nincs telepítve); F7 előtt kötelező. A függőségi fa ismert, a `Cargo.lock` rögzített.

## 5. Határ a CFA4 felé (javaslat, nem döntés)

1. **Folyamat-határ.** A `magnitude-service-server` külön, a CFA4 által indított, loopbackre kötött, tokenes gyermekfolyamat (a terv 8.3 pontja engedi). Indok: A5 (`unsafe`), a toolchain-eltérés (1.91.1 ↔ 1.97.1), összeomlás-elkülönítés (R2.5), az 1,4 M soros forrás nem kerül a CFA4 fő workspace-be.
2. **Forrás-hivatkozás, nem másolat.** Az upstream 92 MB; a repóba nem másolandó. Javasolt minta az FFmpeg-éhez (R5.11): rögzített commit + forrás-SHA-256 egy `packaging/magnitude-version.env`-ben, reprodukálható build-szkript, a build-eredmény nem kerül a repóba. **Ez tulajdonosi döntés** (vendor vs. rögzített hivatkozás): ha vendorolni kell, a terv 8.1/6. pontja szerinti szelektív átvétel külön engedélyt kér.
3. **CFA4-oldal:** `cfa4-ai-runtime-api` (F1, stabil, motor-független), majd `cfa4-magnitude-adapter` (HTTP-kliens a loopback szolgáltatáshoz; nincs upstream típus az alkalmazási rétegben).

## 6. Nyitott kérdések / blokkolók (F0 GO feltételei)

- B1: A3 (letöltés) kikapcsolása/izolálása nincs igazolva → F2 STOP-feltétel, amíg nem igazolt.
- B2: Reprodukálható build (8. pont) eredménye.
- B3: Az upstream `native/llama-cpp-rs` hiánya: nem derült ki, kell-e a `magnitude-service-server` CPU-buildjéhez (a build-kísérlet mutatja).

## 7. Nem vizsgált

A teljes forrás soronkénti átolvasása (1,4 M sor) nem történt meg; az állítások a megnevezett fájlokra és `grep`-találatokra épülnek. A modellminőség, sebesség és a GPU-s viselkedés nincs mérve (nincs GPU a környezetben).

## 8. Build-kísérlet

Lásd a kiegészítést a fájl végén (a build eredménye).

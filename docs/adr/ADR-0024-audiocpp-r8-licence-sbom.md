# ADR 0024 – `audio.cpp` R8.1–R8.3 licenc- és SBOM-tábla (U1, R4.7)

**Állapot:** ELFOGADVA F1 dokumentumként a FINAL 1.1 alapján. R8.4–R8.7 (élő build, teljesítmény, offline packet-teszt, elfogadási döntés) **nincs** lezárva ebben a PR-ben.
**Dátum:** 2026-12-22. Súlyfájl nem került a repóba, modell nem töltődött le.

## R8.1 Funkcionális átvétel

| Átvéve | Elutasítva |
|---|---|
| C++ inferenciamotor + dokumentált C API, opaque handle | WebUI / Studio / Arena |
| TTS, ASR, VAD, align, Voice Design (`vdes`), SFX (`gen`) tokenek | Donor Model Manager |
| CUDA / HIP-ROCm / Vulkan / CPU backendnevek | Automatikus modell- vagy runtime-letöltés |
| Worker + SHM + tartós session | Folyamaton belüli beágyazás a szerkesztőbe |
| | Bundled Silero súly (`assets/framework/models`) |
| | Voicebox Tauri/React/SQLite |

## R8.2 Technikai integráció

Lásd ADR 0022 és ADR 0023. Illesztés: `cfa4-ai-runtime-api` → `cfa4-audiocpp-adapter` → `cfa4-audio-runtime-worker` → opcionális `libaudiocpp.so`. PostgreSQL Voice-táblák: ADR 0025, migráció **nem** ebben a PR-ben (#334).

## R8.3 Licenc és SBOM

### Kód (GPL-3.0-or-later kompatibilis)

| Komponens | Pin | Licenc | CFA4 terjeszti? | Státusz |
|---|---|---|---|---|
| audio.cpp forrás / C API | v0.9.9 `488cdc6f4b2e16ce01f000c5d93e717e70c0ff76` | Apache-2.0 (ShugoAI LLC) | Nem; a felhasználó vagy egy későbbi pinelt csomag adja | Licenc VERIFIED olvasással; élő build NOT VERIFIED |
| C ABI fejléc | ugyanaz a commit, ABI **0.7.0** a fejlécben | Apache-2.0 | A deklarációk átírva `crates/audio-runtime-worker/src/ffi.rs`-be | Fejléc VERIFIED |
| ggml (`external/ggml`) | vendored upstream | MIT | Nem | F0 VERIFIED |
| cJSON | vendored upstream | MIT | Nem | F0 VERIFIED |
| sentencepiece | vendored upstream | Apache-2.0 (LICENSE jelen) | Nem | részleges SBOM |
| cpp-httplib, libyaml, lz4, utf8proc, llama_tokenizer | vendored | F0: NOT VERIFIED fájlonként | Nem | F1: továbbra is NOT VERIFIED; CFA4 nem emeli be a forrást |
| `libloading` 0.9 | crates.io | ISC | Igen, dinamikus betöltéshez | deny.toml ISC engedélyezett |
| CFA4 adapter/worker | ez a PR | GPL-3.0-or-later | Igen | saját kód |

Apache-2.0 → GPL-3.0-or-later: igen (docs/licensing.md §3). Újrahasznált kód: a C deklarációk átírása, nyilvántartás `docs/licensing.md` §5.

### Súlyok (U1: nem blokkolnak; R4.7: CFA4 nem terjeszti)

| Modell / súly | Licenc | Kezelés |
|---|---|---|
| Bármely felhasználói audio.cpp modell | a modell saját licence | SHA-256 + `modelscan` + egyszeri elfogadás a Model Managerben (F3) |
| Silero VAD súly | MIT | **Tilos** bundled; csak felhasználói fájl |
| OmniVoice, MMAudio | CC-BY-NC-4.0 | Figyelmeztetés + egyszeri elfogadás (U1); alapértelmezett katalógusba nem kerül |
| TADA | Llama 3.2 Community | P2, tulajdonosi döntés később |
| Kokoro-82M, Whisper, Piper | lásd F0 | meglévő / nyelvi terv; ez a PR nem köt be új súlyt |

Kódlicenc ≠ súlylicenc. A felület a nem kereskedelmi súlynál figyelmeztet; a CFA4 nem fogadja el a felhasználó helyett a feltételeket (R4.7).

## Nyitott R8 kapuk

- R8.4 élő Ubuntu 26.04 build: NOT VERIFIED
- R8.5 referencia-gépes mérés: NOT VERIFIED
- R8.6 offline 0-packet teszt a natív könyvtáron: NOT VERIFIED (a worker maga nem nyit hálózatot)
- R8.7 tulajdonosi elfogadás a donor átvételéről: a FINAL 1.1 F1/F2 engedély a szerződést és a mock/worker alapot fedi, a natív kiadási csomagot nem

# ADR 0026 – P0 Voice és ASR pipeline (`cfa4-audio-pipeline`, F4/M2)

**Állapot:** ELFOGADVA a `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1 F4/M2 alapján. F2 (`#350`) és F3 (`#352`) a `main`-en van.
**Terv:** FINAL 1.1 §5.4, §9, §10.1 F4, AC-05, AC-08, AC-17, AC-18, AC-19, AC-24, AC-29, D3, D7, U4, U5.
**Kapcsolódó:** ADR 0022, ADR 0023, ADR 0025.

## 1. Döntés

1. Új L3 crate: `crates/audio-pipeline` (`cfa4-audio-pipeline`). Az `audiocpp-adapter` és az `ai-align` L3; a same-layer élek az `xtask` `SAME_LAYER` listáján vannak.
2. A pipeline az `InferenceRuntime` szerződésen át hívja a workert. Nem tölt be `libaudiocpp`-t, nem tölt le modellt (R4.7), nem tartalmaz súlyt.
3. Minden átirat-, VAD- és alignment-időbélyeg `cfa4_time::Tick`. Naptári idő (`AudioJobProvenance.created_at_unix`) `chrono`.
4. Magyar ASR WER/CER gazda: `CFA4-AI-NYELVI-LEFEDETTSEG` **NY-4**. Ez a crate hivatkozik, nem mér.
5. Magyar P0 TTS: Piper `hu_HU-imre`. Kokoro-82M `hu`-t elutasít. A magyar szöveg a `cfa4-tts-text` `Lang::Hu` kapun megy át.
6. MI kimenet: `cfa4.mi.audio.segments.v1` JSON + SRT/WebVTT. Nincs új PostgreSQL séma; `migrate.rs` és a `#334` érintetlen.
7. 35 nyelvkód mátrix: `verified` / `supported` / `unsupported`. F4 szerződéses teszt nem jelöl `verified` státuszt mérés nélkül. A P0 Whisper katalógusban nem szereplő kód (`en-au`, `zh-hant`, `sr-latn`) `unsupported`.

## 2. Határok

| Réteg | Mit tehet | Mit nem |
|---|---|---|
| `cfa4-audio-pipeline` | ASR/VAD/TTS/align orchestration, Tick szegmens, provenance, export | FFI, DB migráció, modellletöltés, NY-4 WER/CER mérés |
| `cfa4-ai-models` / `cfa4-ai-jobs` | P0 katalógus, `AudioJobProvenance` | Qt6, editor idővonal |
| editor / Qt6 | későbbi fogyasztó | ebben a PR-ben nincs változás |

## 3. Következmények

- Élő Whisper/Piper/Silero súlyokkal futtatott minőség `NOT VERIFIED` a felhasználó által telepített modellig; a mock worker szerződéses tesztjei hálózat nélkül futnak.
- A Qt6 Voice Studio panelek az F4 editor-oldali része; ez a PR az AI_modules P0 vertikumát adja.

# ADR 0028 – Voice Studio többsávos modell, diarizáció/szeparáció és Audio MCP kapu

**Állapot:** ELFOGADVA a `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1 M6 (2. kör) alapján (AC-16, AC-17, AC-23, AC-24, AC-25, AC-26, AC-27, R5.12).
**Terv:** FINAL 1.1 §5.4, §7.3, §8, §10.2 M6.
**Kapcsolódó:** ADR 0025 (séma; migráció **nincs**, `#334`), ADR 0026, ADR 0027.

## 1. Döntés

1. A `cfa4-audio-pipeline` (L3) bővül: `VoiceStudioSession` / `VoiceTrack` / `VoiceTake` nem destruktív, verziózott take-ekkel. Az eredeti take soha nem íródik felül. Minden `start_tick` / `duration_tick` `cfa4_time::Tick`.
2. `VoiceDesignSpec` szintetikus hangkarakter a 35 nyelvű mátrixból; valós személy klónozása nélkül működik. `VoiceCapture` csak metaadat (SHA-256, Tick, QC); fájlt nem csomagol és nem tölt le (R4.7).
3. `schedule_conlang_utterance` a meglévő `cfa4-conlang` `ConlangUtterancePlan` / `ConlangSynthesisRequest` típusaiból idővonalra helyezhető take-et és `AudioJobProvenance`-t készít. L3 → L2 él; `cargo xtask layers` engedi.
4. Diarizáció: `DiarizationIndexPayload` `schema_version = "cfa4.mi.audio.diarization.v1"`, tiszta JSON, SQL nélkül. Szeparáció (`Vocals`/`Dialogue`/`Music`/`Effects`/`Ambience`) és denoise/dereverb/dialógus-kiemelés offline, worker-izolált szerződés, hálózat nélkül (AC-09), provenance-szel (AC-17).
5. Szűk Audio MCP katalógus. `audio.voice_consent.grant` / `revoke`, `audio.model.download` / `install`, `audio.license.accept` a kapun mindig `McpGateError::HumanOnlyRequired` (R5.12). `audio.voice_clone.execute` / `audio.voice_conversion.execute` csak aktív, vissza nem vont, le nem járt `HumanGui` hozzájárulással. Minden engedélyezett és elutasított hívás a `cfa4-audit` RFC 8785 JCS SHA-256 láncba kerül; `verify_chain` kimutatja a módosítást.

## 2. Határok

| Réteg | Mit tehet | Mit nem |
|---|---|---|
| `cfa4-audio-pipeline` | Voice Studio szerződés, MI JSON, MCP kapu, mock/offline futtatás | Qt6, SQL, modellletöltés, élő P1 inferencia |
| `cfa4-conlang` | IPA/Tick terv, mock szintézis | idővonal, MCP |
| `cfa4-voice-consent` | `verify_active_consent` | MCP írás |
| `cfa4-store` / `#334` | — | ebben a PR-ben érintetlen |

## 3. Következmények

- A Qt6 Voice Studio panelek az editor M6 része.
- PostgreSQL `ai.voice_*` a `#334` után külön migrációs PR.
- Élő diarizáció/szeparáció/denoise minőség `NOT VERIFIED` a felhasználó által telepített súlyig; a mock szerződés hálózat nélkül fut.

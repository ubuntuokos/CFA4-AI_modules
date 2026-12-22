# ADR 0025 – PostgreSQL `ai.voice_*` és `ai.audio_job_provenance` (migráció a #334 után)

**Állapot:** ELFOGADVA mint séma-ADR. **Migráció ebben a PR-ben nincs.** A nyitott [#334](https://github.com/ubuntuokos/CFA4-AI_modules/pull/334) az `ai` v4 katalógustáblákat viszi; Voice-migráció csak annak beolvasztása után, külön lépésben.
**Terv:** FINAL 1.1 §7.2. F0: meglévő `ai.job` / `ai.model` / `mi.*` nem duplikálható.

## 1. Megtartandó

- `ai.job`, `ai.job_phase` — a TTS/ASR/VAD feladat **ez** a sor
- `ai.model*` , `ai.license_acceptance` — modell-licenc, nem hangklón-hozzájárulás
- `mi.asset`, `mi.transcript`, `mi.segment`, `mi.embedding*`
- Nincs SQLite, nincs második adatbázis

## 2. Tervezett táblák (következő szabad `ai` sémaverzió a #334 után)

FK nem léphet ki a sémából; ahol a határ tiltja, az azonosító érték szerint kapcsolódik.

| Tábla | Szerep | Kapcsolat |
|---|---|---|
| `ai.voice_profile` | `builtin\|designed\|cloned\|conlang` | `model_id` → `ai.model`; `consent_id` nullable, klónnál kötelező (M6) |
| `ai.voice_consent` | `human_only` ledger | `audit_event_hash`; írás csak GUI gesztus (R5.12) |
| `ai.audio_job_provenance` | 1:1 `ai.job` | `job_id` → `ai.job`; forrás/kimenet SHA-256; runtime+backend; `sample_rate`, `channels` |
| `ai.voice_capture` | capture meta | `mi.asset` / `mi.transcript` érték szerint |
| `ai.conlang_profile` | `crates/conlang` perzisztencia | opcionális `voice_profile_id` |

`voice_generation_job` tábla **nem** készül.

## 3. Időzítés

- Hangklónozás D6 szerint M6; a ledger hiánya nem állítja meg az F2 P0 worker-alapot.
- `crates/store/src/migrate.rs` és `cfa4-ai-store` **érintetlen** ebben a PR-ben, hogy a #334 ne ütközzön.

## 4. Következő lépés

A #334 beolvasztása után külön ADR-követő migrációs PR: `ai` v5 (vagy a #334 utáni következő szám), `AiStore` bővítés, provenance írás a job zárásakor.

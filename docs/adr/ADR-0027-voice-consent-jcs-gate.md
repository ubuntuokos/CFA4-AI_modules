# ADR 0027 – M6 `voice_consent` `human_only` kapu és JCS audit-lánc

**Állapot:** ELFOGADVA a `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1 M6 alapján (D6, R5.12, U1/D1, AC-17, AC-25, AC-27).
**Terv:** FINAL 1.1 §7.2–7.3, §8, §10.2 M6.
**Kapcsolódó:** ADR 0025 (séma; migráció **nincs** ebben a lépésben, `#334`).

## 1. Döntés

1. Új L2 crate: `crates/voice-consent` (`cfa4-voice-consent`). Memóriabeli ledger + opcionális JSONL. Nincs SQL, `migrate.rs` és az `ai` migrációk érintetlenek.
2. `grant_consent` / `revoke_consent` csak `ExecutionOrigin::HumanGui`. MCP, CLI, API, ügynök, automatizmus: `ConsentError::HumanOnlyRequired` (R5.12).
3. Audit: RFC 8785 JCS (`cfa4-audit` kanonikus bájtok) és `entry_hash = SHA-256(prev_hash || jcs_payload)`. `verify_chain` kimutatja a bájtos módosítást, a törlést és a sorrendcserét.
4. P1 metaadat a `cfa4-ai-models` katalógusban: licencfigyelmeztetés + egyszeri elfogadás (U1 / MODEL-MANAGER-001 D1). `CC-BY-NC` és `NOASSERTION` soha nem kemény tiltás. R4.7: nincs letöltés, nincs csomagolt súly.
5. `cfa4-audio-pipeline`: Voice Clone / Voice Conversion csak aktív hozzájárulással; a provenance `consent_id` + `audit_hash` hivatkozást kap. Vízjel nincs (R3.4).

## 2. Határok

| Réteg | Mit tehet | Mit nem |
|---|---|---|
| `cfa4-voice-consent` | ledger, `human_only` kapu, JCS lánc, JSONL | Qt6, MCP írás, PostgreSQL |
| `cfa4-ai-models` | P1 metaadat, U1 kapu | modellfájl, letöltés |
| `cfa4-audio-pipeline` | klón/konverzió előfeltétel + provenance | élő P1 inferencia, súly |
| `cfa4-store` / `#334` | — | ebben a PR-ben érintetlen |

## 3. Következmények

- A PostgreSQL `ai.voice_consent` tábla a `#334` után külön migrációs PR.
- A Qt6 Voice Studio beleegyezési párbeszéd az editor M6 része.
- P1 modellek élő licence és minősége `NOT VERIFIED` a felhasználó által telepített súlyig.

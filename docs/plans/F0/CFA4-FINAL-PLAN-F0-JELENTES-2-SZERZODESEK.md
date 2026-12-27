# CFA4-FINAL-PLAN – F0 jelentés, 2. rész: Contract Pack (S1–S5) és megfeleltetések (jóváhagyásra, NEM PR)

**Állapot:** vázlat jóváhagyásra (R1.14a). **Dátum:** 2026-12-05. Az 1. rész: `CFA4-FINAL-PLAN-F0-JELENTES-1.md`.
**Jelleg:** csak dokumentum; a szerződések **tervezet-szintű interfész-vázlatok**, nem kód és nem igazolt aláírások. Ahol meglévő kódhoz igazodnak, a hivatkozást a forrásból ellenőriztem: `CommandSpec` (`crates/engine/src/commands.rs:23`, mezők: `id`, `label`, `menu`, `shortcut`, `params`, `enabled`, `run`), `cfa4_audit::canonical_bytes/event_hash` (`crates/audit/src/lib.rs`), `tasks.outbox` + `subject_for` (`crates/store/src/outbox.rs:35`). Más szignatúrát nem olvastam végig.

## 1. Közös szerződések

**`ApprovalStatus`** (S1, a terv 5.3 szerint): `DRAFT → PENDING_REVIEW → APPROVED | REJECTED`; `SUPERSEDED` (újabb verzió váltotta), `QUARANTINED` (hiba vagy licencprobléma). Szabály: átmenet csak S1-en át; az ügynök nem ír `APPROVED` állapotot (5.1/7. elv).

**`VersionedArtifact`** (S3): `id`, `version` (egész, monoton), `parent` (előző verzió id), `content_hash` (SHA-256; a MI `sha256s1` mintavételes hash csak médiára, ez teljes tartalomra), `approval: ApprovalStatus`, `created_by` (felhasználó | ügynök-azonosító | futtatás), `created_at` (UTC ms, mint a store API-ja). Verziót módosítani tilos, csak újat hozni (hozzáfűzős).

**Eseményszerződés:** az események a meglévő `tasks.outbox` Canonical Envelope-jával azonos felépítésűek, új subject-ok `cfa4.agent.*`, `cfa4.story.*`, `cfa4.approval.*` előtaggal. Az F9 csak a kimenő dobozra ír (1. rész: a busz nincs meg); a subject-névtér bevezetése az Event Fabric gazdájának jegye (H-4).

**Audit:** minden S1-átmenet egy `cfa4_audit` eseményt ír (JCS-kanonizálás, szám nélküli lebegőpont, `event_hash`). Az üzleti változás és az audit egy PG-tranzakcióban (O-10); PG nélkül (A/B réteg) a helyi auditnapló.

## 2. Szolgáltatások

| Szolgáltatás | Felelősség | Szerződés (vázlat) | Meglévőhöz igazítás |
|---|---|---|---|
| **S1 Transaction & Approval Core** (= E1 `open-editors-parity`) | atomikus, revízióhoz kötött szerkesztési terv; jóváhagyási kapu | `propose(plan, base_revision) → PlanId`; `preview(PlanId) → Diff`; `apply(PlanId, approver) → Result<Revision, Conflict>` (egy visszavonási lépés); `reject`; elavult `base_revision` = `Conflict`, részleges alkalmazás tilos | a motorban `s.revision` számláló és `ProjectChanged{revision}` van; a terv-alapú alkalmazás **nincs** (1. rész); minden lépés `CommandSpec`-en át |
| **S2 Agent Platform** | futtatás, jogosultság, keretek, skill-regiszter | `AgentCapability{id, scopes, budgets}`; `AgentRun{id, capability, state, budget_used}`; keretek: token, költség, kör, idő; túllépés = automatikus megszakítás + értesítés | **új** (Agent Runtime nincs); ütemezés: `tasks`; skill-regiszter mintája `skillqa` (tartalomcímzett, nem futtatható, hozzáfűzős napló) |
| **S3 Versioned Artifact Store** | recept-, referencia-, klip-, artefaktum-verziók | `put(artifact) → VersionedArtifact`; `get(id, version)`; `latest(id, status)`; `supersede(id, version)` | gyorsítótár: `cache` séma; nagy fájl tartalomcímzetten; A/B réteg projektfájlban, C/D PG `story`/`agent` |
| **S4 Timeline Adapter** | az egyetlen kapu az idővonalhoz | csak S1-en át ír; `bind(StoryTime → Tick)` (`TimelineBinding`); olvasás: sorozat-pillanatkép revízióval | a meglévő parancsrétegre (`CommandSpec`) képez; a projektmodellt közvetlenül nem írja; `Tick` minden időhöz (R5.10) |
| **S5 Review/QA Framework** | ellenőrzések, jelentések, javítási javaslatok | `Check{id, severity, evidence}`; `QAReport`; `RepairProposal` mindig javaslat, alkalmazás S1-en át | WeftCut-küszöbök OBSERVE módban (H-17) |

## 3. Séma-javaslat (D-18, H-9)

PG séma **csak a C/D rétegnek**: `agent` (`agent.capability`, `agent.run`, `agent.transaction`, `agent.approval`, `agent.task_graph`) és `story` (`story.state`, `story.event`, `story.character`, `story.prop`, `story.scene`, `story.reference_version`, `story.generation_spec`, `story.clip_version`, `story.review`, `story.repair`, `story.timeline_binding`). Mechanika a meglévő szerint: komponensenkénti beágyazott migráció `up`/`down` lépéssel, tanácsadó zár, `cfa4_store.migration`; az `ai` sémánál bevált UUIDv7-azonosító és `timestamptz`/UTC-ms API. A tényleges DDL az F9/F10 feladata és a DATA-PG gazdájának jóváhagyásától függ; itt nincs DDL.

## 4. Megfeleltetések (f)

A Story E2E-01…07 és AC-01…18 megfeleltetése már szerepel a **terv 11. szakaszában** (AC-01…05 → F10; AC-06, 07, 10, 11 → F11; AC-08, 09 → F4/F14; AC-12 → F9/F10; AC-13, 14 → F9/F14/F15; AC-15…18 → F0/F15; E2E-02/03 → F10; E2E-04/05/06 → F11; E2E-01/07 → F14). Átnéztem, hiányt nem találtam; **új megfeleltetési sort nem vezetek fel**, így ez a pont a terv módosítása nélkül teljesül. A motion/AVS AC-k szintén a 11. szakaszban.

## 5. Az F0 átvételi feltételeinek állása (frissítve)

| Feltétel | Állás |
|---|---|
| „meglévő” függőségek státusza igazolt | fájl-szinten igen (1. rész); viselkedés-szinten nem |
| donor-elemek nyilvántartottak | a donor-számok **nem igazoltak** (a donor-repók nem elérhetők); a licenc ismeretlen elemei kizárva |
| szerződések összhangban a meglévő interfészekkel | **vázlat kész (ez a rész)**, jóváhagyásra vár |
| E2E/AC megfeleltetés | **kész**, a 11. szakaszban |
| minden jegy kiadva, minden H-sornak gazdája | **nincs**: a jegyek kiadása és a gazdák megnevezése még nem megerősített |
| H-4…H-9, H-16 jegyek | nincsenek kiadva |

**Az F0 nem zárható**, amíg a jegyek ki nincsenek adva és a H-sorok gazdái nincsenek rögzítve; a terv szövege szerint a (b) pont donor-számainak igazolása is az átvételi feltétel része („minden donor-elem nyilvántartott”), ezért annak „nem igazolt” státuszban hagyása **eltér a terv átvételi feltételétől**, és az R1.2 szerint tervmódosítás.

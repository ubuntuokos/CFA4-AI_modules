# CFA4-AI-JOBS-001 – a `cfa4-ai-jobs` crate terve

> **Állapot:** JÓVÁHAGYVA (István, 2026-12-14: „jóváhagyom véglegesítsd”, #236; megerősítve 2026-12-15); 1.4. A D9 döntés beírva 2026-12-15-én (#241). A jóváhagyás a tervre vonatkozik, nem a crate indítására: a kapukat a 7., a D1-et a 12. pont tartalmazza. · **Dátum:** 2026-12-20 · **Jelleg:** terv. A WP0–WP6 a `main`-en van: WP0 #241, WP1 #243, WP2–WP6 a #260 kötegben (#247, #248, #249, #250); a #274 az AI-F2 `class` modult adta a crate-hez. A WP7 (tartósítás, audit, mérés) és a WP8 (motorba kötés) nyitott.
> **Példányok:** ez a fájl a `ubuntuokos/CFA4-AI_modules` és a `ubuntuokos/CFA4-editor` repó `docs/plans/` mappájában él, azonos tartalommal. A szinkront kézzel kell tartani; ha a két példány eltér, a frissebb a mérvadó (tulajdonosi döntés, 2026-12-14).
> **Alap:** `CFA4-PRAISONAI-AGENT-001-ERTEKELES` (2026-12-14), `CFA4-AI_modules` @ `3e2dc5e` (2026-12-14), `CFA4-editor` @ `main` (2026-12-14), `ADR-0008-ai-processing-layer.md`, `ADR-0017-context-budget.md`, `CFA4-PG-ALLAPOT-ES-ELOREHOZAS-2026-11-27.md`, `CFA4-DATA-PG-001-1.0.md`, `CFA4-TASKSTORE-PG-001.md`.
> **Beolvasztva:** a bírálat 4.2 pontjában javasolt `CFA4-AI-AGENT-001`. Nem készül külön agent-terv; az agent-réteg a 10. pont.

---

## 0. Vezetői összefoglaló

1. Az AI-régió hiányzó crate-je a `cfa4-ai-jobs`. Az `ADR-0008` crate-táblájának 3. sora kijelöli: „Feladattervező | `cfa4-ai-jobs` | L2”.
2. A crate ma nem létezik. A `crates/tasks/README.md` és a `crates/tasks/src/lib.rs` fejléce nevezi meg kliensként; a `xtask/src/main.rs` LAYERS táblájában nincs sora.
3. **A munkát két repó adja.** Az AI-crate-ek (`ai-runtime-api`, `ai-service`, `ai-store`, `ai-model-registry`, `ai-models`, `ai-llmfit`, `magnitude-adapter`) csak a `CFA4-AI_modules`-ban vannak. A közös szolgáltatások (`tasks`, `store`, `audit`, `approval`, `ctx`, `gate`, `plan-review`, `engine`) a `CFA4-editor`-ban vannak. A crate mindkettőre épít, ezért a függőség formája döntés (D9).
4. **A jóváhagyás már kész.** A `cfa4-approval` crate (L2) tartja a hat állapotot és az írásvédett naplót, a szabályával: „only a person approves (an agent, a run or the system never writes APPROVED)”. A crate nem hoz létre új jóváhagyást, hanem ezt használja.
5. **A kimenet-költségvetés már kész.** A `cfa4-ctx` (L2, C1) adja a `Budget`-et, a `HandleStore`-t és a `CtxRef`-et. A crate ezt használja, nem épít újat.
6. **A tároló már kész.** A `tasks` séma v1–v6 (`checkpoint`, `run_history` is) és az `ai` séma (`ai.job`) létezik. Az `ai.job`-ot ma senki nem írja: ezért nyitott a PG-3 kapu, és ezért kell ez a crate.
7. A hiányzó képesség nem az LLM-hívás (az kész), hanem a végrehajtási réteg: agent-szerep, döntési hurok, a jóváhagyás bekötése, handoff, folytatás.

---

## 1. Kiindulás (ellenőrzött tények)

Ellenőrizve 2026-12-14-én, helyi klónban.

| Tény | Bizonyíték |
|---|---|
| `cfa4-ai-jobs` az ADR-0008 3. komponense, L2 | `CFA4-AI_modules`: `docs/adr/ADR-0008-ai-processing-layer.md`, crate-tábla 3. sor |
| A crate nem létezik | egyik repó `crates/` listájában sincs `ai-jobs`; a LAYERS táblában nincs sor |
| Kliensként nevezik meg | `CFA4-AI_modules/crates/tasks/README.md` 4–5. sor; `src/lib.rs` 6. sor |
| Az AI al-fázisok a crate-hez tartoznak | `crates/tasks/src/queue.rs` 10–12. sor: „AI sub-phases (`preparing_model`, `loading`) belong to `cfa4-ai-jobs`” |
| A crate adja a számokat a tervezőnek | `crates/tasks/src/plan.rs` 1–10. sor: a kliens (`cfa4-ai-jobs`, render, proxies) oldja fel a számokat, plain `ExecutionPath`-okat ad |
| A `tasks` séma kész (v1–v6) | `crates/store/src/migrate.rs`: `task`, `transition`, `outbox`, v4 `schedule`/`checkpoint`/`estimate`/`run_history`, v6 `session_task` |
| Az `ai` séma kész | `crates/store/src/migrate.rs`: `ai.job` (`task_id UNIQUE`, `capability`, `implementation`, `route_decision`), `ai.model*`, `ai.license_acceptance`; írás: `crates/ai-store/src/lib.rs` `NewAiJob`, `put_job` (hívó nélkül) |
| A folytatás mechanizmusa kész | `TaskStore::checkpoint_keyed`, `record_run`, `runs_for`, `current_estimate`; a `queue` bérlete folytat, nem indít újra |
| A minta, amit követni kell | `crates/tasks/src/index.rs`: `IndexJob` + `IndexStage` + `resume_stage(task)` |
| A motor kliens-oldala kész | `crates/engine/src/task_host.rs`: `admit`, `end`, `decide`, `preview`, `fit`, `schedule`, `set_journal`; napló: `TaskJournal` |
| A parancsok megvannak | `crates/engine/src/commands.rs`: `tasks.list`, `tasks.decide` (`runNow|nextSlot|cancel`), `tasks.check`; minta: `cmd!`/`query!` |
| **A jóváhagyás kész** | `CFA4-editor/crates/approval/README.md` és `src/lib.rs`: `ApprovalStatus` (DRAFT, PENDING_REVIEW, APPROVED, REJECTED, SUPERSEDED, QUARANTINED), `ApprovalLedger`, `ApprovalRecord`, `Approved` token, `Actor`; „only a person approves” |
| **A kimenet-költségvetés kész** | `CFA4-editor/crates/ctx/src/lib.rs`: `Budget`, `classify`, `Applied`, `Envelope`, `HandleStore`, `CtxRef` (`ctx://`), lapozás |
| **A kapu-réteg kész** | `CFA4-editor/crates/gate/README.md`: hét szakasz, `approval_input` az S1 jóváhagyási rekordhoz |
| Az audit lánc kész | `crates/audit/src/lib.rs`: RFC 8785 szűkített formája, `SHA-256("cfa4-audit/v1"‖0x00‖canonical)`, `prev_hash` lánc |
| A homokozó profiljai | `crates/sandbox/src/profile.rs`: 9 `ProcessKind`; **agent-host nincs köztük** |
| Az `ai-service` csak szállító | `CFA4-AI_modules/crates/ai-service/src/api.rs`: 11 útvonal, csak inference; licenc-útvonal szándékosan nincs (R5.12) |
| Az `ai.*` motorparancs nincs | `crates/engine/src/commands.rs`: nincs `ai.*` parancs; a `cfa4-route` `ai` családja csak útvonalválasztás |

**Pontosítás az 1.0-hoz képest:** a `checkpoint`/`run_history` táblák nem hiányoznak (v4 kész); a bekötés helye nem az `ai-service`; a `crates/skills` fejlesztői készség-ellenőrző, nem futásidejű eszköztár.

---

## 2. A két repó felosztása

| Hol | Mi van ott | A crate mit használ belőle |
|---|---|---|
| `CFA4-AI_modules` | `ai-runtime-api`, `ai-service`, `ai-store`, `ai-model-registry`, `ai-models`, `ai-llmfit`, `magnitude-adapter`, `tasks`, `store`, `audit`, `sandbox`, `engine` (régebbi példányok), AI ADR-0008, ADR-0017 | `InferenceRuntime`, `ModelRegistry`, `NewAiJob`/`put_job`, `cfa4_tasks` |
| `CFA4-editor` | `tasks`, `store`, `audit`, `approval`, `ctx`, `gate`, `plan-review`, `redline`, `engine`, `route`, `sandbox`, `automation` — AI-crate nincs | `ApprovalLedger`, `Budget`/`CtxRef`, `TaskHost`, `checkpoint_keyed`, `run_history` |

Következmények:

- A `tasks`/`store`/`engine` **mindkét** repóban létezik, eltérő állapotban. D7 szerint a frissebb példány a mérvadó, fájlonként összevetve. A sekély klón minden fájlra a csúcs commit dátumát adja, ezért az összevetés előtt `git fetch --unshallow` kell.
- A `cfa4-ai-jobs` az AI-repóba kerül, de három dolgot csak az editor ad: jóváhagyás, költségvetés, DB-vezérelt `TaskHost`. Ennek formája nyitott döntés (D9).

---

## 3. Alapdöntések

- **D-A Réteg és portok.** A crate L2. Három port: `AiJobStore` (az `ai.job` sora; a `cfa4-ai-store` felületét követi), `JobJournal` (write-behind, a `TaskJournal` szerződésével: soha nem blokkol, soha nem bukik el), `ToolHost` (eszközhívás parancs-id szerint).
- **D-B Nincs új Tool Broker.** Az eszközlista az engine parancsregisztrumából jön. A hosszú hívásra az `automation` `LONG_COMMANDS` + `wait: true` + progress minta érvényes.
- **D-C Tárolás.** Az adatbázist csak a `cfa4-store`/`cfa4-ai-store` éri el; a crate porton kér, a bekötést az alkalmazás végzi.
- **D-D Nincs új tábla.** Futásállapot: `tasks.task.doc` (`jsonb`) + `ai.job`. Folytatás: `tasks.checkpoint`. Előzmény: `tasks.run_history`. A crate csak ír ezekbe.
- **D-E Agent-definíció.** Fájl-alapú TOML manifest, verziókezelve; nem adatbázis-tábla.
- **D-F Egy terv-azonosító.** A bírálat `CFA4-AI-AGENT-001` javaslata ide olvad (10. pont).
- **D-G Jóváhagyás a meglévő naplóval.** A lépés-szintű jóváhagyás a `cfa4-approval` `ApprovalLedger`-ére megy: a crate `PENDING_REVIEW` állapotba tesz, és **személy** hagyja jóvá. A crate soha nem ír `APPROVED`-ot, és nem ad `Approved` tokent magától.
- **D-H Kimenet-költségvetés a meglévő crate-tel.** A korlát a `cfa4-ctx` `Budget`-je; a crate csak kéri és méri, a vágást a szállítási réteg (`automation`) végzi.
- **D-I (a D9 döntés) Függőség a két repó között.** A `cfa4-ai-jobs` nem függ cross-repo crate-től. Az `approval`, `ctx` és `gate` típusai portok mögé kerülnek (`ApprovalPort`, `OutputBudgetPort`); az engine (editor) köti be a valódi típusokat. Ok: a git-függőség behúzná az editor workspace-ét, és a `cfa4-tasks`/`cfa4-store` két példánya összeférhetetlen típusokat adna. A crate csak AI-repó crate-ektől függ: `cfa4-tasks` (L2), `cfa4-ai-runtime-api` (L2) – mindkettő `SAME_LAYER` él –, valamint `cfa4-audit` (L1). Az `ai-store` (L5) nem lehet függőség, ezt a `AiJobStore` port kerüli el. A WP4-es engine-kötés ezért az AI-repó `crates/engine` példányában van (`ai_tools.rs`); az editor engine kódja nem változik (csak a sandbox `AgentHost` profil és a `security.status` tesztlista szinkronja). A WP5 `ai.job.approve` parancsa ezért az editor engine-jében él (`crates/engine/src/commands.rs`, `Session.approvals`), ahol a `cfa4-approval` `ApprovalLedger` és az ADR-0017 human-only út elérhető.

---

## 4. A crate tartalma (modulok)

| Modul | Tartalom | Mire épül |
|---|---|---|
| `job` | `AiJobSpec`: `capability`, `implementation`, `task_id` (`<prefix>-<uuid>-<n>` minta), `route_decision` | `NewAiJob`, `IndexJob` |
| `agent` | Manifest: szerep, instrukció, engedélyezett eszköz-idek, modell, korlátok; betöltés, validálás | `serde`, `ModelManifest` |
| `step` | Egy lépés: megfigyelés, modellválasz, eszközhívás kérése és eredménye | `InferenceRequest`/`InferenceResponse` |
| `run` | Hurok és állapotgép (5. pont); korlátok kényszerítése | `CancellationToken`, `plan::Job` |
| `approval` | Bekötés a `cfa4-approval`-ba: `ApprovalRecord`, `ApprovalStatus`, várakozás, lejárat | `cfa4-approval` (L2) |
| `handoff` | Átadás: állapot, felelősség, visszaadás | `run_history` |
| `plan` | A `cfa4_tasks::plan::plan` bemenete: `Job { class, work_units }` és `ExecutionPath`-ok a worker manifestből (v5), golden-korláttal (v7) | `plan::plan`, `Tolerance::admits` |
| `budget` | A `try_reserve` döntés leképezése (`Run`/`Wait`/`block`) és a kimenet-korlát | `cfa4-tasks`, `cfa4-ctx` |
| `audit` | Lépés-esemény a kanonikus formával | `cfa4-audit` |
| `store` | `AiJobStore`, `JobJournal` portok | `cfa4-ai-store`, `cfa4-store` |
| `tool` | `ToolHost` port | `cfa4-engine` parancsai |

A crate nem tartalmaz: saját LLM-klienst, erőforrás-kezelőt, adatbázis-klienst, homokozót, MCP-szervert, jóváhagyás-tárat, költségvetés-számítót.

---

## 5. Állapotgép

A `queue` állapotai az SDK host report v2 szerintiek; az AI al-fázisok a crate-hez tartoznak:

```text
scheduled → queued → waiting → block
running: preparing_model → loading → planning
         → step(n): PENDING_REVIEW → APPROVED | REJECTED → tool_call → observation
         → … → finalizing
succeeded | failed | cancelled | paused | cancelling
```

- A `preparing_model` és `loading` a `queue.rs` szerint ehhez a crate-hez tartozik, tehát itt kap állapotot és naplót.
- A `PENDING_REVIEW`/`APPROVED`/`REJECTED` a `cfa4-approval` `ApprovalStatus` értékei; a crate nem vezet saját állapotnevet ugyanarra.
- **Korlátok:** `max_steps`, falóra, `max_tool_calls`, kimenet-költségvetés, `CancellationToken`. Minden korlát tipizált hiba stabil kóddal (`AIJOB_STEP_LIMIT`, `AIJOB_WALL_TIME`, `AIJOB_TOOL_BUDGET`, `AIJOB_OUTPUT_BUDGET`).
- **Megszakítás** lépéshatáron: a félbehagyott lépés nem ír checkpointot.
- **Erőforrás:** `Wait` esetén a feladat a sorban marad, nem lesz `failed`.
- **Idő:** a hívó adja át (UTC ms), ahogy a `cfa4-tasks` mindenhol.

---

## 6. Munkacsomagok

- **WP0 – Döntések és réteghely.** D7/D9 eldöntése. Az `ai-jobs` sor a LAYERS táblába (L2) és a `docs/architecture.md`-be; a `ai-jobs → tasks` és `ai-jobs → ai-runtime-api` azonos rétegű él a `SAME_LAYER` listába.
  *Kész, ha:* `cargo xtask layers` zöld. *Állapot:* D9 eldöntve (D-I), a LAYERS/SAME_LAYER sor és az architektúra-sor bejegyezve.
- **WP1 – Típusok és manifest.** `AiJobSpec`, `AgentManifest`, `AgentStage`, `Step`.
  *Kész, ha:* ismeretlen mező, ismeretlen eszköz-id, hiányzó modell, rossz korlát elutasítva stabil hibakóddal.
  *Állapot:* a crate létrejött (`crates/ai-jobs`), a négy típus és a manifest-validálás kész, stabil `AIJOB_*` hibakóddal; a tesztek zöldek.
- **WP2 – Tervezés a queue-hoz.** `ExecutionPath`-ok a manifestből, `Job`, döntés-leképezés `Run`/`Wait`/`NeedsApproval`/`Unavailable`.
  *Kész, ha:* `Wait` → `waiting`, `NeedsApproval` → `PENDING_REVIEW`, `Unavailable` → `block` indoklással.
  *Állapot:* a `plan` modul kész: `paths_from_manifest` (v5 `paths`, v7 `validated.golden.worst`), `plan_job` (`cfa4_tasks::plan::plan`), `Disposition::from_plan` (`Run` → `running`, `Wait` → `waiting`, `NeedsApproval` → `PENDING_REVIEW`, `Unavailable`/`InvalidPaths` → `blocked` indoklással); a tesztek zöldek.
- **WP3 – Döntési hurok.** `submit`/`submit_stream`/`cancel_job` fölött, hamis runtime-nal.
  *Kész, ha:* AC-02, AC-05, AC-12 zöld; a lépésszám a `tasks.checkpoint`-ba kerül.
  *Állapot:* a `run` modul kész: `run_job` (`submit`/`submit_stream`/`cancel_job`, hamis runtime-nal, minden korlát stabil kóddal, megszakítás lépéshatáron, lépésenként egy audit-esemény a `cfa4-audit` láncon), a `store`, `tool` és `audit` portok; a lépésszám a `JobJournal` checkpointjába kerül; a tesztek zöldek.
- **WP4 – Eszközök.** `ToolHost` port; engine-oldali `run()`; a hívás sandbox-profilban.
  *Kész, ha:* tiltott eszköz `AIJOB_TOOL_DENIED`; engedély nélküli osztály nem hívható; D5 döntés rögzítve.
  *Állapot:* a `ToolHost` port (`crates/ai-jobs/src/tool.rs`) és az engine-oldali kötés az AI-repó engine-ében (`crates/engine/src/ai_tools.rs`: `run()`, `EngineToolHost`, `HUMAN_ONLY`, `TOOL_DENIED`) kész; az új `AgentHost` `ProcessKind` profil (D5) mindkét sandbox-példányban kész. A profilon belüli futtatás még nincs meg: az `EngineToolHost::call` az engine saját folyamatában hívja a `Session::execute`-t, a profilt csak adatként adja (`profile()`), és a `cfa4_sandbox::apply` egy folyamatnak csak egyszer, visszafordíthatatlanul fut. A külön `AgentHost` folyamat (a profillal elindítva) és az IPC a motorral a WP8 része; a tesztek zöldek.
- **WP5 – Lépés-szintű jóváhagyás.** `cfa4-approval` `ApprovalLedger` + `ai.job.approve` engine-parancs a `tasks.decide` minta szerint (id, verzió-ellenőrzés, `approve|reject|expire`).
  *Kész, ha:* az `APPROVED` bejegyzést csak személy írhatja (humán parancs, ADR-0017-human-only-parancsok); jóváhagyás nélkül nem fut író parancs; az elutasítás lezárja a futást; a döntés az audit-láncba kerül; a licenc-elfogadás **nem** ezen az úton megy.
  *Állapot:* az `approval` modul kész (`ApprovalStatus`, `ApprovalDecision`, `ApprovalRequest`, `ApprovalPort`; a port nem ír `APPROVED`-ot, AC-15); a hurok író eszközhívás előtt `PENDING_REVIEW`-t kér, és csak `Approved` után futtat (`approved = true`), az elutasítás/lejárat stabil kóddal zárja a futást, a döntés az audit-láncba kerül (`ai.job.step` `approval` mező, illetve `ai.job.approval` esemény); az `ai.job.approve` parancs az editor engine-jében él (`HUMAN_ONLY`, `tasks.decide` minta, `approve|reject|expire`, verzió-ellenőrzés `CONFLICT_STALE_VERSION`, `cfa4-approval` `ApprovalLedger` a `Session`-ben); a `ToolHost` a `needs_approval` + `approved` flaggel hívódik; a valódi `ApprovalPort` adapter (`LedgerApprovalPort`) az editor engine-jében él (`crates/engine/src/ai_jobs_approval.rs`), a `Session.approvals` `ApprovalLedger`-jére kötve (`Arc<Mutex<ApprovalLedger>>`), és az `ai.job.approve` a döntését a `cfa4-audit` láncába írja (`Session.ai_job_audit`, `ai.job.approve` esemény); a `cfa4-ai-jobs` crate a `CFA4-AI_modules` adott commitjából vendorozott pillanatkép (`vendor/cfa4-ai/`, `SOURCE_MANIFEST.json`, `scripts/dev/vendor_ai_jobs.py`), így nincs Cargo git-függőség (F1-02); a host-ba kötés a WP8 dolga; a tesztek zöldek. A WP5 tulajdonosi döntései (2026-12-16): a parancs az editor engine-jében él a `cfa4-approval` naplóval; a `HUMAN_ONLY` lista bővítése (ADR-0017) jóváhagyva; a lejárat útja: a futás jelez (`Expired`, `AIJOB_APPROVAL_EXPIRED`, audit-esemény), a napló-bejegyzést személy zárja (`action: "expire"`).
- **WP6 – Handoff.** Egy szint.
  *Kész, ha:* mindkét futás a `run_history`-ban; az első futás audit-lánca lezárt.
  *Állapot:* a `handoff` modul kész: `Handoff` (állapot, felelősség, visszaadás; egy szint, D3), `RunRecord` (a `tasks.run_history` sor mezői a `TaskStore::record_run` határaival), `RunHistory` port (`record_run`), `HandoffRuns` és `handoff_run`. Az első futás a `run_history` porton rögzül, az audit-láncát egy `ai.job.handoff` záró esemény zárja (a lánc utolsó eseményéhez kapcsolva, `AuditChain::continue_after`), majd a második futás a handoff állapotából indul (ez az első megfigyelése) és szintén a `run_history`-ba kerül; megszakadt első futás rögzül, de nincs handoff esemény és nincs második futás; a tesztek zöldek. A `record_run` adapter a `cfa4-store`-hoz a WP7 dolga.
- **WP7 – Tartósítás, audit, mérés.** `AiJobStore`, `JobJournal`; `put_job`, `checkpoint_keyed`, `record_run`; lépésenként egy audit-esemény.
  *Kész, ha:* AC-03, AC-06, AC-13 zöld; az `ai.job` sora végre íródik (ez zárja a PG-3 kaput).
- **WP8 – Bekötés a motorba.** `ai.job.submit|list|approve|cancel` parancsok a `cmd!`/`query!` makróval; a `cfa4-cli serve` köti be a store-t és a journalt; a `ToolHost` valódi futtatása a külön `AgentHost` folyamatban (`cfa4_sandbox::apply(profile)` a folyamat elején, IPC a motorral). Az `ai-service` **nem** változik.
  *Kész, ha:* a futás indítható, listázható, jóváhagyható, megszakítható; a `tasks.list` is mutatja; MCP-n `wait: true` progress és `notifications/cancelled` leállítás.

---

## 7. Kapuk és állapotuk

Ellenőrizve 2026-12-20-án a `CFA4-AI_modules` `main` ágán (`6a3e66cc9`). Kapu csak akkor szerepel lezártként, ha a kilépési feltétel a repóban igazolt.

| Kapu | Mit ad | Állapot (2026-12-20) |
|---|---|---|
| **AI-F6** (`ADR-0008`, „F6 – PyTorch és LLM”) | a crate indítási engedélye | **nyitott.** A kapu kilépése (első generatív család a `run-minspec.sh` alatt) nincs meg. A `main`-en van az F6-1 közös PyTorch-környezet (`e1bc5e397`, #280) és az F6-2 PyTorch-worker váz (`9e32aead6`, `72dcc350f`, #319); a GPU-s fizikai teszt a `docs/development/deferred-physical-tests.md` szerint nyitott. A `cfa4-ai-jobs` WP0–WP6 ettől függetlenül már a `main`-en van. |
| **F0-motor** | worker-oldali indítás; a bírálat H6 pontja szerint ketté kell bontani | **tulajdonosi döntés kell.** A `docs/plans/CFA4-AI-UTEMTERV-2026-11-27.md` 83. és 98. sora továbbra is külön indítási engedélyt kér; a `main` történetében nincs későbbi „mehet” az F0-motorra. |
| **PG-2** | `schedule`, `checkpoint`, `estimate`, `run_history` | **séma kész**; a korábban hiányzónak jelölt kaputesztek a `crates/store/src/pg2_gate.rs`-ben vannak (`72a9531d0`), és a `main` `cfa4-pg` futása (`6a3e66cc9`, run 50559687209) zöld. A D-5 `uuid` fele nincs alkalmazva (`crates/store/README.md` 29. sor; `crates/store/src/migrate.rs` 82. sor). A kaput ez a terv nem jelöli lezártnak. |
| **PG-3** | `ai.job`, licenc-elfogadás, jobállapot a DB-ben | **séma kész**; a kapu **nyitott.** Az `ai.job`-ot a `cfa4-ai-runner` már írja (AI-F2-WP4a #304, WP4b `b1bb1f878` / #319; `crates/ai-runner/tests/gate.rs`). A `cfa4-ai-jobs` WP7 tartósítása (`AiJobStore` adapter, `put_job` a crate futásából) nincs a `main`-en, ezért a WP7 „kész, ha” sora és a PG-3 kilépése nincs kész. |
| **PG-C** | DB-vezérelt ütemezés a `TaskHost`-ban | **nyitott**, külön munka. A `QueueBackend` trait megvan (PG-C-1, `76a54d69e`); a `TaskHost` alapértelmezett sora memóriában él (`crates/engine/src/task_host.rs` 17. sor). `DbQueue` adapter nincs. A crate memóriasorral is működik. |
| **ADR-0017 C4** | ellenőrzőpont/folytatás az asszisztens felé | külön terv; ezzel a crate-nal nem azonos. Az `ADR-0017-context-budget.md` 20. sora: C4 az E1, E3 és AI F6 után, külön tervvel. |

A bírálat H1, H2, H6 hibái előfeltételek. Ezt a terv nem javítja, csak jelzi.

---

## 8. Elfogadási feltételek

| Kód | Feltétel |
|---|---|
| AC-01 | A manifest-validálás minden hibás bemenetet elutasít, stabil hibakóddal |
| AC-02 | Minden korlát tipizált hibával áll meg |
| AC-03 | Lépésenként pontosan egy audit-esemény; a lánc visszajátszható |
| AC-04 | Jóváhagyás nélkül nem fut író parancs |
| AC-05 | Megszakítás lépéshatáron; a checkpoint megmarad |
| AC-06 | Újraindítás után nincs kétszer futó lépés |
| AC-07 | Handoff után mindkét futás a `run_history`-ban van |
| AC-08 | `cargo xtask layers` zöld, a crate L2, a `SAME_LAYER` él bejegyezve |
| AC-09 | Nincs `unwrap`, `expect`, `panic!` teszten kívül |
| AC-10 | Ellenséges manifest és lépés-JSON nem okoz pánikot |
| AC-11 | `try_reserve` elutasítás `Wait`/`block`, nem `failed` |
| AC-12 | Azonos scriptelt válaszokból azonos audit-események |
| AC-13 | Az `ai.job` sor és a `tasks.checkpoint` szakaszok a futás végére írva vannak |
| AC-14 | Az `ai-service` API változatlan |
| AC-15 | Az `APPROVED` bejegyzés kizárólag a `cfa4-approval` naplón és személyen át jön létre; a crate agent-ágon nem tud jóváhagyni |
| AC-16 | A kimenet-korlát a `cfa4-ctx` `Budget`-jét használja; a crate nem vág szöveget maga |

---

## 9. Tesztek

- **Egység:** korlátok, állapotgép, manifest, `AgentStage` számozás és `after_checkpoint`, hash-lánc, jóváhagyás-átmenetek.
- **Integráció:** hamis `InferenceRuntime` és hamis `ToolHost`; folytatás checkpointtól; megszakítás; tiltott eszköz; `Wait` foglalás; handoff; `APPROVED` nélküli író hívás elutasítva.
- **Adatbázis:** eldobható klaszter a `cfa4-store` mintájára; PostgreSQL nélkül kihagy, `CFA4_PG_REQUIRE=1` esetén bukik.
- **Ellenséges bemenet:** csonkolt és túl nagy JSON, `catch_unwind` alatt.

---

## 10. Az agent-réteg

1. **Agent-szerep:** manifest.
2. **Handoff:** állapot, felelősség, visszaadás.
3. **Döntési hurok:** megfigyelés → modellválasz → eszközhívás → eredmény, az 5. pont korlátaival.
4. **Lépés-szintű jóváhagyás:** a `cfa4-approval` naplóján, személyi döntéssel.

Kizárt (a bírálat 3.2 pontja): új táblacsoport, `ModelRouter`, `AgentExecutor`, új Tool Broker, modellletöltés, pénzügyi budget és felhő-fallback, `chrono`. Kizárt továbbá: új jóváhagyás-tár és új költségvetés-számító (D-G, D-H).

---

## 11. Kockázatok

| Kockázat | Kezelés |
|---|---|
| A crate két repóra épül (2. pont) | D9 döntés a függőség formájáról; a verziót rögzíteni kell |
| A `tasks`/`store`/`engine` példányai eltérnek a két repóban | D7: a frissebb példány; összevetés teljes klónnal |
| L2 crate és adatbázis-igény | portok (D-A, D-C) |
| Az F6 kapu kétértelmű (H6) | a terv nem indít kódot a kapu előtt |
| Nem determinisztikus modell | csak hamis runtime-mal tesztelünk |
| Az AI-repó CI-je korábban `skipped` Rust-ellenőrzéseket mutatott | a „zöld” állításhoz futási bizonyíték kell |
| Az `ai-service` és a motor határa elmosódik | AC-14 |
| Két ADR-0017 van (`context-budget`, `human-only-parancsok`) | minden hivatkozás fájlnévvel; a számrendezés a bírálat H1 körébe tartozik |

---

## 12. Nyitott tulajdonosi döntések

| Kód | Kérdés | Javaslat |
|---|---|---|
| D1 | A crate most létrejöjjön, vagy az F6 után? | **Eldöntve: a crate létrejött.** WP0 kész (#241: L2 sor, `SAME_LAYER` élek, architektúra-sor), WP1 kész (#243), WP2–WP6 kész a `main`-en (#260 köteg: #247–#250; `crates/ai-jobs`: `AiJobSpec`, `AgentManifest`, `AgentStage`, `Step`, `Disposition`, `run_job`, `ToolHost`, `ApprovalPort`, `Handoff`, stabil `AIJOB_*` hibakódok; a WP4 kötése az AI-repó engine-jében: `crates/engine/src/ai_tools.rs`). A #274 az AI-F2 `class` modult adta hozzá. A WP7–WP8 nyitott. |
| D2 | Hol él a manifest? | Repóban, verziózva |
| D3 | Milyen mély a handoff? | Egy szint |
| D4 | Mit kérjen jóváhagyás? | Csak az író parancsok |
| D5 | Hol fusson az eszköz? | **Eldöntve (2026-12-15): új `AgentHost` `ProcessKind`** a sandbox-profilban; az eszközhívás ebben a profilban fut |
| D6 | Hol éljenek a portok implementációi? | `AiJobStore`: `cfa4-ai-store`; `JobJournal`: `cfa4-store`; `ToolHost`: `cfa4-engine` |
| D7 | Melyik repó mérvadó? | **Eldöntve: a frissebb példány**, fájlonként |
| D8 | Ki írja az `ai.job` sort? | A crate, a futás elején |
| D9 | Milyen formában függ a crate a `CFA4-editor` crate-jeitől (`approval`, `ctx`, `tasks`, `store`)? | **Eldöntve (D-I): nincs cross-repo crate-függőség.** Az `approval`, `ctx` és `gate` típusai portok mögé kerülnek (`ApprovalPort`, `OutputBudgetPort`); az engine (editor) köti be a valódi típusokat. A crate csak AI-repó crate-ektől függ: `cfa4-tasks` (L2), `cfa4-ai-runtime-api` (L2), `cfa4-audit` (L1) |
| D10 | Hol él az `ai.job.approve`, és hogyan záródik a lejárat? | **Eldöntve (2026-12-16).** A parancs az editor engine-jében él (`CFA4-editor/crates/engine/src/commands.rs`) a `cfa4-approval` `ApprovalLedger` naplóval (`Session.approvals`); a `HUMAN_ONLY` lista bővítése (ADR-0017) jóváhagyva: a megosztott belépés `HUMAN_ONLY_REFUSED`-dal elutasítja, csak a GUI saját felhasználói útja (`execute_human`) futtatja. A lejárat: a futás jelez (`ApprovalDecision::Expired` → `AIJOB_APPROVAL_EXPIRED`, `ai.job.approval` audit-esemény `EXPIRED` döntéssel), a napló-bejegyzés `PENDING_REVIEW`-ben marad, amíg egy személy az `ai.job.approve` `action: "expire"` akcióval `REJECTED`-re zárja `expired` megjegyzéssel (vagy `expired: <megjegyzés>`) |

---

## 13. Ellenőrzés

**Ellenőrizve 2026-12-14-én:** `CFA4-AI_modules` @ `3e2dc5e`: `crates/` lista, `xtask/src/main.rs` LAYERS/SAME_LAYER, `crates/tasks/{README.md,src/lib.rs,src/queue.rs,src/plan.rs,src/index.rs,src/journal.rs}`, `crates/store/src/migrate.rs`, `crates/store/src/tasks.rs`, `crates/store/src/tasks/history.rs`, `crates/store/README.md`, `crates/ai-store/src/lib.rs`, `crates/ai-service/src/{api,lib,main}.rs`, `crates/ai-runtime-api/src/{traits,types}.rs`, `crates/engine/src/{task_host.rs,commands.rs}`, `crates/audit/src/lib.rs`, `crates/sandbox/src/profile.rs`, `crates/automation/src/{long_job,server}.rs`, `docs/adr/{ADR-0008-ai-processing-layer.md,ADR-0017-context-budget.md}`, `docs/plans/{CFA4-PG-ALLAPOT-ES-ELOREHOZAS-2026-11-27.md,CFA4-TASKSTORE-PG-001.md,CFA4-DATA-PG-001-1.0.md}`. `CFA4-editor` @ `main`: `crates/` lista, `crates/approval/{README.md,src/lib.rs}`, `crates/ctx/src/lib.rs`, `crates/gate/README.md`, `docs/adr/` lista, `docs/plans/` lista.

**Nem ellenőrizve:** a `cfa4-plan-review` és `cfa4-redline` belső felülete; a `cfa4-gate` `approval_input` pontos típusa; a worker SDK manifest v5/v7 teljes szövege; a `mi.job_checkpoint` és `tasks.checkpoint` viszonya.

**Ellenőrizve 2026-12-20-án** a `CFA4-AI_modules` `main` @ `6a3e66cc9` állapotán: `crates/ai-jobs/` (WP1–WP6 modulok + `class`), `crates/ai-jobs/README.md`, `xtask/src/main.rs` LAYERS/SAME_LAYER, `docs/architecture.md` `ai-jobs` sor, `crates/engine/src/ai_tools.rs`, `crates/sandbox/src/profile.rs` `AgentHost`, `crates/store/src/pg2_gate.rs`, `crates/store/README.md` D-5, `crates/ai-runner/`, `crates/engine/src/task_host.rs`, `docs/adr/ADR-0017-context-budget.md`, `docs/plans/CFA4-AI-UTEMTERV-2026-11-27.md`, `docs/development/deferred-physical-tests.md`. A `CFA4-editor` `docs/plans/CFA4-AI-JOBS-001.md` példánya ettől a fájltól eltér; a kézi szinkron külön lépés.

**Ez a dokumentum nem módosít kódot, nem hoz létre branchet, nem commitol és nem pushol.**

---

## Változásnapló

- 2026-12-14: első terv (jóváhagyásra).
- 2026-12-16: WP0–WP1 állapot a fejlécben; WP2–WP6 állapotsorok a 6. pontban.
- 2026-12-20: a fejléc, a 7. pont kaputáblája és a 12. pont D1 sora a `main` ellenőrzött állapotára igazítva (WP0–WP6 kész, WP7–WP8 nyitott). Nyitott tulajdonosi döntés nem lett eldöntöttnek jelölve.

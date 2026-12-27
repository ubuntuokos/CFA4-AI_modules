# CFA4-FINAL-PLAN – a négy videó-AI specifikáció egységes, végső terve

> **Állapot:** **VÉGLEGES (FINAL), JÓVÁHAGYVA: István, 2026-12-05.** A terv összes döntési sora (D-1…D-27, C-1…C-20, S-1…S-12, H-1…H-22, G-1…G-13) ELDÖNTVE. **A jóváhagyás magára a tervre vonatkozik; az F0 indítása külön „F0 mehet” utasítást kér, addig fejlesztés nem indul.** Nem PR, nincs ág, nincs issue, nincs implementáció.
> **Dátum:** 2026-12-04 · **Nyelv:** magyar · **Szerző:** Claude (projekt-szál)
> **Egyesíti a négy specifikációt:**
> 1. `CFA4-DEV-AWESOME-AGENT-VIDEO-SKILLS-001` FINAL 1.0 (AVS-01…12, ügynök-képességréteg)
> 2. `CFA4-DEV-VIDEO-SHOTCRAFT-001` FINAL 1.0 (Motion & Shot Recipe Engine)
> 3. `CFA4-DEV-MOTION-VIDEO-SKILL-001` FINAL 1.0 (produkciós szakaszok és minőségkapuk; ez az első egyesítésbe, a `CFA4-DEV-AGENT-VIDEO-SKILLS-SHOTCRAFT-PLAN.md`-be már bekerült)
> 4. `CFA4-AI-STORY-CONTINUITY-001` FINAL 1.0 (Story Continuity & Multi-Agent Video Production Engine, StateWeaver-donor, F0–F9, AC-01…18)
>
> **Alap:** `/mnt/project-files/plans/CFA4-DEV-AGENT-VIDEO-SKILLS-SHOTCRAFT-PLAN.md` (13 fázis, D-1…D-10, C-1…C-17). Ez a terv azt **felváltja**, de szerkezetét és a már eldöntött irányait megtartja. Ahol a repó újabb dokumentuma miatt javítottam rajta, a 3.3 szakasz felsorolja.
> **Elolvasott repóanyag:** `VISION.md`, `AGENTS.md`, `CLAUDE.md`, `docs/coordination.md`, ADR-0006 (a 2026-11-07-i és 11-11-i kiegészítéssel), `CFA4-TASKSTORE-PG-001`, `CFA4-DATA-PG-001` 1.0, `CFA4-EVENT-FABRIC-001` 1.0 és illesztési melléklete, `CFA4-AI-ORCHESTRATION-F2-001`, `CFA4-AI_modules` ADR-0008, `CFA4-MEDIA-INTELLIGENCE-001` 2.0, `CFA4-VFX-001`, `docs/open-editors-parity.md` (Kinewright), a SkillEvaluator D1 terv. A kód állapotát (mi fut ténylegesen) **nem** ellenőriztem; ahol ez számít, „nem ellenőrzött”-nek jelölöm, és az F0 audit feladata.
> **Ez a terv nem ad implementációs engedélyt** (`AGENTS.md` R1.1, R1.2a; `coordination.md` §2.10). Jóváhagyás csak a kifejezett „jóváhagyva” vagy „mehet”.
> **Megjegyzés a „négy terv” azonosításáról:** a koordinátori megbízás a három korábbi specként az AVS-t, a ShotCraftot és a már egyesített fájlt nevezte meg. A fájl viszont három donor-specifikációt tartalmaz (AVS, ShotCraft, Motion Video Skill), ezért a negyedikkel együtt négy önálló specről beszélek. Ha a „három korábbi” más volt, kérlek jelezd; a 2. szakasz mátrixa könnyen javítható.

---

## 1. Rövid összefoglaló (ezt érdemes elolvasni)

A négy specifikáció **négy réteg egyetlen rendszerben**, és sok közös szolgáltatásra támaszkodik. A lényeg: **a négy spec ugyanazt az öt dolgot írja le négyszer** (ügynökmodell, jóváhagyási kapu, verziózott artefaktum, idővonal-adapter, felülvizsgálat/QA), ezért ezeket egyszer építjük meg, közös szolgáltatásként.

| Réteg | Mi ez | AI kell hozzá? | Forrás-spec |
|---|---|---|---|
| **A. Recipe & Motion Engine** | deklaratív mozgás-, shot-, átmenet-, tipográfia-, stílusrecept; előnézet; alkalmazás az idővonalra | Nem | ShotCraft |
| **B. Production Gate Engine** | produkciós szakaszok, kapuk, BLOCK→FIX→RECHECK, emberi review | Nem | Motion Video Skill |
| **C. Agent Video Layer** | tervező, szerkesztő, QA, variáns, B-roll, kompozíció | Igen | AVS |
| **D. Story Continuity Engine** | történeti/karakter/kellék/helyszín-állapot, referenciaverziók, generálás-review-javítás, többügynökös gyártás | Igen | Story Continuity |
| **Közös szolgáltatások** | Tranzakció és Approval Gate, Ügynök-platform, Verziózott artefaktum, Idővonal-adapter, Review/QA-keretrendszer | – | mind |

**Építési sorrend:** közös alapok és A → B → C-alapok → D-adatréteg → generálás/review → ügynök-intelligencia → többügynökös koordinátor → release-kapu. Az A és B AI nélkül teljes értékű; a C és D csak ezek fölé, helyi AI-rétegre kerülhet. **Az AI sosem szerkeszt közvetlenül:** javaslatot (RecipePlan, `AgentEditTransaction`, RepairProposal) állít elő, amelyet a felhasználó előnézet után hagy jóváhagyni.

**A legfontosabb összevonások:**

1. **Egy Approval Gate**, nem négy (Story §11, AVS „felhasználói jóváhagyás”, Motion Gate Engine, ShotCraft Apply-engedély): egy közös állapotgép (`DRAFT → PENDING_REVIEW → APPROVED | REJECTED | SUPERSEDED | QUARANTINED`).
2. **Egy tranzakciós mechanizmus** (validálás → előnézet → diff → engedély → commit → egy visszavonási lépés): a recept-alkalmazás, az `AgentEditTransaction` és a story-klip beillesztés ugyanazt használja.
3. **Egy ügynökmodell**: az AVS Skill Registry-bejegyzése és a Story Agent Capability Model ugyanaz az objektum (szerep, eszközlista, olvasási/írási hatókör, token- és futási keret, újrapróbálkozási limit, jóváhagyási igény, audit).
4. **Egy Idővonal-adapter**, két ügyféllel (recept-eredmény, story-klip); a projekt idővonala az egyetlen igazságforrás, nincs párhuzamos idővonal.
5. **Egy ütemező**: a `tasks` séma (TASKSTORE-PG-001); a Story „Production Scheduler” csak ügyfél, nem új ütemező.
6. **Egy review/QA-keretrendszer**, pluginszerű ellenőrzésekkel (gate-mérés, editorial QA, kontinuitás-review).
7. **Egy verziózott-artefaktum modell** (hash, szülőverzió, jóváhagyási állapot) a receptekre, referenciákra, kapu-artefaktumokra és klipverziókra.

**Négy ütközés / fontos javítás (a döntések István által 2026-12-04-én eldöntve, 10. szakasz)** (részletek a 3. szakaszban és a 10. szakaszban):

1. **PostgreSQL – az előző tervem javítása.** Az ADR-0006 kiegészítései, a TASKSTORE-PG-001 és a DATA-PG-001 már jóváhagyták az egyetlen `cfa4` klasztert modulonkénti sémával (`tasks`, `ai`, `cache`, `mi`, …). A Story-spec PG-igénye tehát **megengedett**, csak új sémát (`story`, `agent`) kell hozzá jóváhagyni, és a szerkesztő PG nélkül is teljes értékű marad (DATA-PG R3, P12, P14). Az első tervben ezt túl szigorúan („PG tilos”) írtam; ez javítva (3.3, D-2′).
2. **A donor-skill kódját a CFA4 nem futtatja** (`VISION.md` §5), a StateWeaver ráadásul kutatási referencia, és a spec CC BY-NC-SA-ról ír → **tiszta, adat- és ötletszintű átvétel**, a donor kódjának olvasása nélkül (D-1, D-13).
3. **Külső (felhős) videógenerátor-szolgáltatók** a Story-specben („Provider Adapter”, költségkövetés) ↔ `VISION.md` §2.3 (az MI helyi) és §8 (a felhős kivétel nyitott tulajdonosi döntés) → az első kiadásban helyi modellek; a felhős provider kikapcsolt, amíg István nem dönt (D-12).
4. **Erőforrás-hatóság és költségkorlát:** az Event Fabric illesztési melléklet E1/Q1 szerint a CFA4-nek még nincs erőforrás-hatósága, ahhoz külön terv kell. A Scheduler-követelmények (VRAM, költségkeret) ezért **ügyfélként** a `tasks` sémára épülnek, és a keretek betartatása addig az ügynök-futtatóban él (D-16).

---

## 2. A négy spec összevetése

### 2.1 Mit ad mindegyik

| Terület | AVS | ShotCraft | Motion Video Skill | Story Continuity |
|---|---|---|---|---|
| Recept/motion katalógus, előnézet | AVS-06/07 (tervezés, validáció) | **fő tartalom** | – | – |
| Produkciós szakaszok, minőségkapuk | AVS-02 (workflow) | – | **fő tartalom** | – (review-pipeline) |
| Ügynök-képességek, tervező, szerkesztő | **fő tartalom** | AI Shot Planner | – | Scene Director, Story/Shot Planner, Asset/Generation/Review/Repair agent |
| Történeti/karakter/kellék/helyszín-állapot | – | – | CharacterProfile (egyszerű) | **fő tartalom** |
| Referenciaverziók | – | Recipe version | Artifact revision + hash | **Reference Version Manager** |
| Jóváhagyási kapu | „felhasználói jóváhagyás” | Apply-engedély | GateRun, HumanReview | **Approval Gate** (6 állapot) |
| Idővonal-integráció | AgentEditTransaction | Timeline Adapter | EditSequenceLink | Timeline Adapter + Story Binding |
| Ütemezés, költség | erőforrásbecslés | adaptív előnézet | – | **Production Scheduler**, Cost Tracking |
| Adattár | PostgreSQL (Skill Registry) | Recipe Registry | – | PostgreSQL, 31 tábla, pgvector |
| Események | `VIDEO_AGENT_*` | – | – | 16 `STORY_*` / `CLIP_*` esemény |

### 2.2 Átfedések és összevonásuk

| # | Átfedés | Az egyes specek | Egyesített megoldás | Gazda a terven belül |
|---|---|---|---|---|
| O-1 | **Jóváhagyási kapu** | Story §11 (6 állapot, 8 kötelező pont); AVS: jóváhagyás nélkül nincs módosítás; Motion: GateRun/HumanReview; ShotCraft: Apply | Egy `ApprovalRecord` + egy állapotgép. A Motion-kapuállapotok (PASS, BLOCKED, REVIEW_PENDING …) a *kapu eredményei*, nem jóváhagyási állapotok; a kapu eredménye az `ApprovalRecord` bemenete. | F4 (mag), F8, F10 |
| O-2 | **Ügynök-/képességmodell** | AVS Skill Registry + Agent Runtime; Story §9.3 Capability Model | `AgentCapability` = Skill Registry bejegyzés kiterjesztve a Story mezőivel (Allowed Tools, Read/Write Scope, Token/Execution Budget, Retry Limit, Approval Requirements, Audit Record) | F9 |
| O-3 | **Ügynök-szerepek** | AVS-01 Planner, AVS-04 Shot, AVS-05 ritmus, AVS-08 script→videó; Story: Director, Story Planner, Shot Planner, Asset, Generation, Review, Repair; ShotCraft AI Shot Planner | Egy szerepkatalógus: Planner (AVS-01 + Director), Story Planner (AVS-08 + Story Planner), Shot Planner (AVS-04 + ShotCraft planner + Story Shot Planner – **egy** ügynök), Asset Agent, Generation Agent, Review Agent (AVS-11 + Continuity Review), Repair Agent, Editor Agent (AVS-03) | F12–F14 |
| O-4 | **Workflow-motor / koordinátor** | AVS-02 (feladatgráf, checkpoint, újratervezés), AVS-12 (kompozíció); Story F5 Multi-Agent Coordinator | Egy `TaskGraph` + checkpoint a `tasks` séma fölött; a koordinátor a gráf végrehajtója, a Director a tervezője | F9, F14 |
| O-5 | **Ütemező, költség, erőforrás** | AVS: erőforrásbecslés; ShotCraft: adaptív előnézet; Story §12: Task Queue, GPU/VRAM, Cost | `tasks` séma (TASKSTORE-PG-001, `FOR UPDATE SKIP LOCKED`, bérlet, ütemezés); a Story-állapotkészlet leképezve a `tasks.state`-re; költség a `tasks`/`ai` rekordokon | F9, F11 |
| O-6 | **Modellkezelő** | AVS: Model Manager; Story §16: Provider Adapter; Story: nincs automatikus letöltés | Nincs új Model Manager: a `CFA4-AI_modules` ADR-0008 AI-réteg és modellkezelő az egyetlen; a Provider Adapter e fölötti vékony kapcsolat | F11 |
| O-7 | **Idővonal-adapter** | ShotCraft §4F; Story §7; AVS Agent–Editor Operation Adapter; Motion EditSequenceLink | Egy Timeline Adapter, egy deklarált interfész; ügyfelei: recept-eredmény, story-klip, ügynök-tranzakció. Projektfájl-séma csak additív bővítés (`story_binding`, `recipe_ref`) | F4 |
| O-8 | **Review/QA** | AVS-11 editorial QA; Motion QA-kapuk; Story Clip Review Pipeline | Egy review-keretrendszer: közös `ReviewReport` (probléma, súlyosság, bizonyosság, javasolt javítás), pluginszerű ellenőrzések. Eredménykészlet: PASS / WARNING / REVIEW_REQUIRED / FAIL / NOT_EVALUATED (a Motion-ban: gépi mérés PASS/WARN/BLOCK, szubjektív mindig REVIEW). | F8, F11, F13 |
| O-9 | **Verziózás** | Recipe version; Motion revízió+hash; Story Reference Version (hash, szülő, jóváhagyás) | Egy `VersionedArtifact` (id, verzió, szülő, hash, állapot). A jóváhagyott verzió nem írható felül. | F1, F8, F10 |
| O-10 | **Audit** | AVS: visszakövethető; Story AC-13; Motion: napló | Egy `cfa4_audit` (ADR-0008-audit): az üzleti változás és az auditesemény egy PG-tranzakcióban | F9 |
| O-11 | **Események** | `VIDEO_AGENT_*`; 16 Story-esemény | Egy eseménytér az Event Fabricben (`cfa4.*` subjectek, kritikus eseményhez outbox, entitásonkénti sorszám: Q9/Q10); a két névkészlet összevonva, a Story-eseményszerződés mezői (Event ID, Type, Project ID, Source Module, Entity ID/Version, Timestamp, Correlation ID, Payload Version) az alap | F9 |
| O-12 | **Skill/donor-befogadás** | AVS: SkillEvaluator/SkillSpector Tier 1–3; Story: licenctiszta saját implementáció | Egy intake: SkillEvaluator D1 (kész) és a további szintek, ahogy elkészülnek; végállapotok: ACCEPTED, ACCEPTED WITH RESTRICTIONS, DUPLICATE, REJECTED, QUARANTINED, NEEDS REVIEW | F0, F9 |
| O-13 | **Média- és jelenetadat** | AVS-04/10: Media Intelligence; Story: pgvector referenciakeresés, hasonló jelenetek | Egy forrás: Media Intelligence (`mi` séma, `cfa4-mi-*`); a Story nem épít saját vektorindexet (Story §14.3 is ezt írja) | F10, F12 |
| O-14 | **Qt6-felület** | Agent Video Workspace; Recipe Browser; Production Workspace; Story Continuity Studio (12 felület) | Egy „Producer” munkaterület négy panelcsoporttal (Recipes, Production, Agent, Story); nem külön alkalmazás | F5, F8, F14 |
| O-15 | **Tárolási kapcsolat a projekttel** | Receptek: projekt/könyvtár; Story: PG | Projektfájl = hivatkozás + hash + a jóváhagyott állapot pillanatképe; PG = történet, audit, keresés (D-11) | F4, F10 |
| O-16 | **Review és tranzakció** | S1 (jóváhagyás), E1/E2 (Kinewright), WeftCut review-alap és Tack | Egy review-rendszer az E1 tervén: baseline = a felhasználó által utoljára elfogadott állapot, egészben elfogadás/visszaállítás, Tack = nem tartalom (13. szakasz W-1) | F4, F9 |
| O-17 | **Audit/QA szabálytábla** | AVS-11, Motion QA-kapuk, WeftCut `check_composition` | Egy szabálytábla (azonosító, súlyosság, küszöb, irány, egysoros kérés, megfigyelt hiba); a stílus csak szigoríthat (W-3) | F8, F13 |

### 2.3 Komponens-összevonási térkép (hova lesz a négy spec komponense)

| Közös szolgáltatás | Beolvasztott spec-elemek |
|---|---|
| **S1 Transaction & Approval Core** (Rust, UI nélkül) | ShotCraft Apply/Revert, AVS `AgentEditTransaction`, Story Approval Gate (8 pont), Motion HumanReview |
| **S2 Agent Platform** | AVS Skill Registry/Agent Runtime/Composition, Story Capability Model/Isolation, Motion „provider nélkül is fut” elv |
| **S3 Versioned Artifact Store** | Recipe Registry, Reference Version Manager, Motion ProductionArtifact, Story clip_versions |
| **S4 Timeline Adapter** | ShotCraft Timeline Adapter, Story Timeline Adapter + Binding, AVS Editor Adapter, Motion EditSequenceLink |
| **S5 Review/QA Framework** | AVS-11, Motion QA/GateRun, Story Review Pipeline + Repair Proposal |

---

## 3. Ütközések és eltérések a repó dokumentumaival

Jelölés: **K** = kötelező szabály ellenében (dönteni kell), **E** = eltérés/pontosítás, **I** = információ. A C-1…C-17 számozás az első egyesített tervből öröklődik; az új ütközések S-1-től.

### 3.1 Az első egyesített tervből öröklött ütközések (C-1…C-17 eldöntve, István, 2026-12-05)

| # | Típus | Lényeg | Állapot | Döntés |
|---|---|---|---|---|
| C-1 | K | A donor skillek „Live Agent Evaluation / Harness / Sandbox” futtatása ↔ `VISION.md` §5: a skill kódját a CFA4 nem futtatja, az import nem aktiválás | **ELDÖNTVE** | A termék csak adatot tölt be (deklaratív recept, sablon, metaadat). A futtatásos értékelés a fejlesztői láncban (`cfa4_devtools/skillqa`) marad. D-1  |
| C-3 | K | „CPU-only fallback” az ügynökökre ↔ `VISION.md` §5: az AI alsó határa 12 GB GPU + 16 GB RAM, önálló GPU nélküli AI-út nincs | **ELDÖNTVE** | CPU-only az A/B rétegre; az AI-lépések a határ alatt „nem támogatott”. D-3  |
| C-4 | K | ThinkRail és Claude Code CLI mint termékkomponens ↔ AI-ORCHESTRATION-F2: ThinkRail szünetel; Claude Code a fejlesztői útvonal | **ELDÖNTVE** | Sem a ThinkRail, sem a Claude Code nem termékfüggőség; az ügynök-réteg a helyi AI-rétegre épül  |
| C-5 | K | Frame/FPS/f64 másodperc időparaméterek ↔ R5.10 (`cfa4_time::Tick`) | **ELDÖNTVE** | Minden idő Tick, a frame csak megjelenítés. A Story-spec öt időtípusa (Story/Scene/Clip/Timeline/Asset Validity Time) is Tick-alapú, a „Story Time” sorrendi/érvényességi intervallum, nem falióra  |
| C-6 | K | „Motion Primitive Layer / Timeline Adapter új” ↔ `CFA4-VFX-001`: nincs második motor/kiértékelő/formátum | **ELDÖNTVE** | Leképező réteg a meglévő kulcskocka-/VfxGraph-modellre. D-4  |
| C-7 | K | Tipográfiai animáció ↔ `CFA4-TITLE-CREDITS-001` 1.1 a gazda | **ELDÖNTVE** | A tipográfiai receptek a TITLE-CREDITS kliensei (F6b)  |
| C-8 | E | 3D kamera, exploded view, részecske, displacement ↔ `VISION.md` §8: a 3D mélysége nyitott | **ELDÖNTVE** | Első kiadás 2D/2.5D; a 3D tételek nyilvántartva: H-1. D-8  |
| C-9, C-10 | E | SkillEvaluator/Skill Registry/Agent Runtime/Event Fabric „meglévő” | **ELDÖNTVE** | Terv/ADR szintű; F0 kódszintű capability audit  |
| C-11 | E | Asset (SFX, minták) ↔ R4.2/R4.3/R6.4 | **ELDÖNTVE** | Recept-adat és asset külön licenckezelés; SFX csak licenc-audit után, letöltve  |
| C-12 | E | Upstream-nevek ↔ R3.5 (`test_independence.py`) | **ELDÖNTVE** | A repóba kerülő szövegben nincs upstream-név  |
| C-13 | E | NVIDIA/AMD/Intel és CPU kapuk ↔ R0.4, R1.15, R5.3 | **ELDÖNTVE** | Referenciagép + CPU; a halasztott fizikai tesztről sor a `deferred-physical-tests.md`-be  |
| C-14 | E | Külön „workspace”-ek ↔ R5.7 (új felület Qt6-ban) | **ELDÖNTVE** | Egy Producer munkaterület  |
| C-16 | I | Sok donor, sok fázis ↔ R1.3, R1.6, R1.11 | **ELDÖNTVE** | Donoronként/fázisonként külön PR és jóváhagyás  |
| C-17 | I | A terv helye ↔ R1.14, `coordination.md` §2.11 (repó, PR) | **ELDÖNTVE** | István szabálya (md-fájl jóváhagyásra, PR nélkül) érvényes. D-10  |
| C-18 | K | A WeftCut stackje: Electron 44, TypeScript, Node 24, PixiJS/WebGPU, Windows/macOS/Linux | AGENTS.md R5.1 (csak Linux x86_64), R5.7/VISION §2.1 (Qt6), Rust-first; a tervben Node/npm/böngésző nem része a terméknek | **ELDÖNTVE** | Csak elvek, adatformátum-minták és szabálytáblák; kód és futtatókörnyezet nem. A WeftCut MIT, tehát kód átvétele jogilag lehetne (R3.1: fejléc + nyilvántartás), de a stack miatt nincs mit átvenni  |
| C-19 | K | A WeftCut Motifs (HTML/CSS/SVG/WebGL, Chromium CDP) | D-9 és C-4: böngészőfuttatókör nincs; VISION §2.1: Qt6 | **ELDÖNTVE** | Nem vehető át. Az elv (az állapot az abszolút idő függvénye; jóváhagyás nélkül nem kerül könyvtárba; a projekt kódja addig nem fut, amíg a felhasználó meg nem bízik benne) átmegy a CFA4 saját, deklaratív receptjeire; ügynök által írt mozgás a CFX/VfxGraph alapján nyilvántartva: H-5 (D-26)  |
| C-20 | E | A WeftCut felhős beszéd- és látásszolgáltatói (reqwest), közvetlen FFmpeg-gyermekfolyamat | VISION §2.3, D-12; R5.2 (csak `cfa4-route` routeren át) | **ELDÖNTVE** | Nem vehető át; a CFA4 helyi AI-rétege és routere marad  |

### 3.2 Új ütközések a Story Continuity specből (S-1…S-12 eldöntve, István, 2026-12-05)

| # | Típus | A specifikáció állítása | A repó mit mond | Állapot | Döntés |
|---|---|---|---|---|---|
| **S-1** | **K** | A Story-állapot, a referenciák, a generálási feladatok és a review-rekordok **PostgreSQL-ben** élnek, 31 táblával | ADR-0006 (+2026-11-07/11-11 kiegészítés), TASKSTORE-PG-001, DATA-PG-001 (2026-11-15): egy `cfa4` klaszter, **modulonként saját séma és szerep** (`backlot`, `cfa4_audit`, `cfa4_files`, `tasks`, `ai`, `cache`, `mi`, `registry`, `train`); második DB-motor nincs; **a vágás, lejátszás, mentés soha nem függ az adatbázistól**, az AI-funkciók DB nélkül érthető üzenettel kikapcsolnak (DATA-PG R3, P12, P14) | **ELDÖNTVE** | Új sémák: `story` és `agent` (D-18; a DATA-PG sématérképét módosítani kell). A Story/Agent funkció AI-funkció, tehát DB nélkül kikapcsol; a projekt DB nélkül is megnyílik, mert a projektfájl a jóváhagyott állapot pillanatképét és a hivatkozásokat tartalmazza (D-11). Nincs második DB, nincs külön vektorindex (pgvector csak az `mi` sémán át).  |
| **S-2** | **K** | „Provider Adapter”: külső videógeneráló szolgáltatók, költségbecslés, rate limit, API-hitelesítő adatok | `VISION.md` §2.3: az MI helyi, a felhasználó adatai nem hagyják el a gépet; §8: a kivételes, kifejezett engedéllyel használható felhős szolgáltatás nyitott tulajdonosi döntés | **ELDÖNTVE** | A Provider Adapter absztrakt marad, az első kiadásban csak helyi providerek (az AI-réteg modelljei). Felhős provider kikapcsolva, amíg István a §8-at el nem dönti; addig a költségkövetés csak helyi erőforrás- és időköltséget rögzít. D-12  |
| **S-3** | **K** | StateWeaver mint donor, a licenc „CC BY-NC-SA 4.0-t jelez”, kód- és promptátvétel tilos | R3.2: licenc nélküli/nem GPL-3-kompatibilis kód nem vehető át; NC licenc összeegyeztethetetlen a GPL-lal; `licensing.md` §5 | **ELDÖNTVE** | A StateWeaver csak elvi referencia. A repó LICENSE-ét az F0-ban ellenőrizni kell (**nem ellenőriztem**). Javaslat: a megvalósítást végző szál a donor **kódját és promptjait ne olvassa**; csak a publikus tanulmányi leírás szintjén használja az elveket (tiszta szoba). A repóba donor-eredetű szöveg, prompt vagy séma nem kerül. D-13  |
| **S-4** | **K** | Production Scheduler: CPU/GPU/VRAM/RAM/provider-rate-limit alapú ütemezés, költségkorlát, automatikus megszakítás | Event Fabric illesztési melléklet E1/Q1: a CFA4-nek nincs erőforrás-hatósága, ehhez külön terv kell; TASKSTORE-PG-001 adja az ütemezést (`tasks`) | **ELDÖNTVE** | Nem építünk második ütemezőt: a Story feladatai `tasks.kind = ai-video` típusú feladatok; az erőforrás-/költségkeret betartatása az ügynök-futtatóban (S2) él, amíg az erőforrás-hatóság terve el nem készül. D-16  |
| **S-5** | **E** | Event Fabric: 16 saját esemény, „nem hozhat létre párhuzamos eseményrendszert” | Event Fabric 1.0 (NATS JetStream + Valkey, outbox Q9, sorszám Q10) jóváhagyva; kód: nem ellenőrzött | **ELDÖNTVE** | Az események a meglévő Event Fabric sémájába, `cfa4.story.*` / `cfa4.agent.*` névtérrel; F0 ellenőrzi, hogy az Event Fabric kódja létezik-e. Ha nincs, a Story/Agent eseményei az F9 előfeltételére várnak  |
| **S-6** | **E** | „Rust + Qt6 GUI-kötés” a Story Studiohoz | ADR-F8: a Qt6 a motorhoz a `cfa4-cli serve` felületén át fér; R5.7 | **ELDÖNTVE** | A Story Studio panelkészlet a `python/cfa4_qt/`-ban, a meglévő parancs-/vezérlőcsatornán; minden művelet parancs (id, címke, paraméter, enabled, run)  |
| **S-7** | **E** | „Rust implementáció” a teljes Story-motorra | R5.4/R5.4a: nem-Rust komponens engedett, ha nem lassítja a CFA4-et; a BacklotHub Pythonban készülhet, de csak szerkesztőfolyamaton kívül | **ELDÖNTVE** | A Story/Agent kontraktus és állapotgép Rust (a médiaút közelében), a modellhívó/review-worker lehet külön folyamat. A Rust PG-meghajtó (`tokio-postgres` vs `sqlx`) az első Rust-író kapun dől el (ADR-0006 11-11 kiegészítés: TASKSTORE PG-fázis vagy EF-R1); ez **függőség**  |
| **S-8** | **E** | Script- és forgatókönyv-kezelés (Story Planner), review/jóváhagyás | BacklotHub G2-22 (script breakdown) és G2-13 (review/approval) tervek ugyanezt érintik; R5.4a: a BacklotHub szerkesztőfolyamaton kívül | **ELDÖNTVE** | Átfedési jegy a BacklotHub-gazdának (R1.4). A Story-motor a forgatókönyvet interfészen veszi át, nem építi újra a breakdownt; az Approval Gate a *szerkesztőn belüli* AI-eredmények jóváhagyása, a BacklotHub-review a produkciókezelés – ez a határ, javaslat: nem olvasztjuk össze  |
| **S-9** | **E** | „Agent Isolation”, „Prompt Injection” védelem, tool allowlist | `VISION.md` §5 (skill tartalma adat), AGENT-RULES-001, never-crash | **ELDÖNTVE** | Közös S2 szabály: a generált szöveg/metaadat soha nem utasítás; minden ügynök fail-closed. Megfelel a spec-igénynek  |
| **S-10** | **E** | 38 PG-tábla, külön `agent_runs`, `approval_records`, `production_cost_records` | DATA-PG: modulonként séma, UUIDv7, `cfa4_audit` közös | **ELDÖNTVE** | A tábla-lista összevonva (7. szakasz): közös táblák az `agent` sémában, történet-táblák a `story` sémában; költség a `tasks`/`ai` rekordokon  |
| **S-11** | **I** | „Nincs automatikus modellletöltés” (AC-18) | `VISION.md` §5: modell csak licenc- és forrásrögzítéssel, a felhasználó tudtával | **ELDÖNTVE** | Egyezik. H3 Ref2VA opcionális provider, kötelező függőség nincs  |
| **S-12** | **I** | Dokumentációs lista (18 .md fájl: ARCHITECTURE.md, STORY_STATE_MODEL.md …) | R1.14: terv/jelentés `docs/plans/`; a kódhoz tartozó doksi a repóban | **ELDÖNTVE** | A 18 dokumentumot a megfelelő fázisban, a `docs/` alatt hozzuk létre, a közös szolgáltatások dokumentációját egyszer (nem négy példányban)  |

### 3.3 A korábbi egyesített terv javításai

| Mi volt | Mi lett és miért |
|---|---|
| **C-2 / D-2:** „a PG nem lehet a médiaútban; a recept- és produkciós metaadat projektfájlban él, a PG csak opcionális tükör” | **Pontosítva (D-2′):** az A és B réteg (recept, gate) továbbra is projektfájl + felhasználói könyvtár, mert AI nélkül és DB nélkül is működnie kell (DATA-PG R3). A C és D réteg (AI) viszont használhatja a jóváhagyott PG-klasztert új `agent` és `story` sémával. A javítás oka: a DATA-PG-001 (2026-11-15) és a TASKSTORE-PG-001 egyetemesen megengedi a modulonkénti sémát; az első tervem csak az ADR-0006 eredeti szövegét vette alapul. |
| Három spec | Négy spec; a Story-réteg új fázisai (F10, F11, F14) és új közös szolgáltatások |
| 13 fázis (F0–F12) | 16 fázis (F0–F15), a közös alapok (S1–S5) előrehozva az F4/F9-be |
| D-1…D-10 | D-1…D-10 maradnak (D-2 → D-2′), új: D-11…D-20 |
| – | **2026-12-04, István jóváhagyásával beillesztve:** MoviePy mint elvi donor (F0 b2), opcionális ismétlődés-/hurokpont-keresés (F2), felhasználása az F13 redundancia-felismerésében és az F8 beat grid periódus-bemenetében. Termékfüggőség nincs. A módosítás nem jelent új fázist. |
| – | **2026-12-05:** WeftCut-donor (13. szakasz), az S1 viszonya az E1/E2/E5/E6-hoz javítva (4. szakasz, O-16/O-17, C-18…C-20), D-21…D-27 felvéve NYITOTTként. A korábbi D-1…D-20 és a MoviePy változatlan. |
| – | **2026-12-05, véglegesítés:** István jóváhagyta a tervet; a D-21…D-27, C-18…C-20 és H-18 sorok ELDÖNTVE. Az F0 indítása külön utasítást kér. |

---

## 4. A meglévő képességek elhatárolása (ne építsük újra)

| Terület | Meglévő/jóváhagyott terv | Hogyan kapcsolódik |
|---|---|---|
| Effektek, motion graphics | `CFA4-VFX-001` | A recept-leképezés célja; csak a hiányt pótoljuk |
| Címek, stáblista, Lottie | `CFA4-TITLE-CREDITS-001` 1.1 | A tipográfiai receptek klienseként |
| Média-keresés, jelenet-, objektum-, vektoradat | `CFA4-MEDIA-INTELLIGENCE-001` 2.0 (`mi` séma, pgvector) | AVS-04/10 és a Story referenciakeresés elsődleges forrása |
| Skill-befogadás | SkillEvaluator D1 (kész), SkillSpector lock | A donor-skill intake kizárólag ezen át |
| Eseménybusz | `CFA4-EVENT-FABRIC-001` 1.0 | `cfa4.story.*`, `cfa4.agent.*` események |
| Adatréteg, ütemezés | `CFA4-DATA-PG-001`, `CFA4-TASKSTORE-PG-001` | `story` és `agent` séma (D-18); a Scheduler = `tasks` |
| MI-réteg, modellkezelő | `CFA4-AI_modules` ADR-0008, ADAPTIVE-CAPABILITY-001 | Provider Adapter, erőforrás-becslés itt |
| Audit | `cfa4_audit`, ADR-0008-audit | Minden ügynöki, generálási, review-, jóváhagyási esemény |
| Felirat, beszéd, hang | Subtitle Studio, Voice Studio, Kokoro, Whisper | AVS-08 és audio-gate |
| Ügynökbiztos szerkesztés | `docs/open-editors-parity.md` **E1–E15** (tulajdonos által 2026-10-27-én jóváhagyott teendők, még kód nélkül): **E1** atomikus, revízióhoz kötött szerkesztési terv (`plan.prepare/commit/discard`, egy visszavonási lépés); **E2** ügynökönkénti ág; **E3** MI-asszisztens panel; **E4** típusos incidensek; **E5** mérhető ügynöki teljesítmény (MI-tesztsor); **E6** kis MCP-felület (`command_describe`); **E15** storyboard és ütemelemzés | **Javítás (2026-12-05):** az S1 tranzakciós mag **nem új**: az E1 megvalósítása, az `AgentEditTransaction` az E1 terve, az AVS-09 variánsok az E2 ágai, az MI-tesztsor az E5. Ezek gazdája az E-sorozat; átfedési jegy (R1.4, D-27); csak az E1-ben nem szereplő elemet (jóváhagyási állapotok, review-alap, Tack) adjuk hozzá |
| Produkciókezelés, script breakdown, review | BacklotHub (G2-13, G2-22) | S-8 határvonal |
| Vezérlőfelület | `crates/engine`, `cfa4-cli serve`, MCP | Minden képesség parancs |

**Kódszintű leltár-pontosítás (F0, 2026-12-05; változás: 15. szakasz).** A fenti sorok „meglévő” jelzése nem jelent mindenhol kész kódot. A `ubuntuokos/CFA4-editor` `main` (`5502b57`) leltára szerint: **kód van** a PG-meghajtóhoz és a `tasks`/`ai`/`cache`/`mi` sémákhoz (`crates/store`, `crates/tasks`, `crates/mi`), a `cfa4_audit`-hoz és az MCP-felülethez; **az Event Fabricből csak a kimenő doboz** (`tasks.outbox`) van meg, busz-kliens (JetStream/Valkey) nincs; **Agent Runtime nincs**; a skill-regiszter csak a SkillEvaluator QA-oldala (`skillqa`), nem futásidejű ügynök-regiszter; az **E1 terv-alapú atomikus alkalmazás kódja nincs igazolva** (csak a revíziószámláló és a `ProjectChanged` esemény). Részletek: F0 jelentés 1. rész.

---

## 5. Egységes architektúra

### 5.1 Elvek

1. **Minden parancs** a `crates/engine`-ben; a Qt6-felület és az ügynök ugyanazt hívja.
2. **Deklaratív adat, nem kód.** Recept, skill, sablon adat; nincs donor-kód a termékben.
3. **Nem destruktív.** Forrásmédia és eredeti szerkesztés érintetlen; minden módosítás tranzakció (S1).
4. **Szerkeszthető eredmény.** Kulcskocka, réteg, kamera, szöveg, maszk, átmenet – nem flattenelt videó.
5. **Auditálható.** Minden művelet `cfa4_audit` + Event Fabric.
6. **Adaptív, nem tiltó.** A recept és az előnézet gyengébb gépen is elérhető; az AI-lépések a `VISION.md` §5 határa alatt „nem támogatott”.
7. **Fail-closed, korlátos autonómia.** Az ügynök sosem ír jóváhagyott állapotot, nem módosítja az idővonalat, nem törli a referenciát, nem kerüli meg az Approval Gate-et, nincs korlátlan ciklus (token-, költség-, kör-, időkorlát, automatikus megszakítás, felhasználói értesítés).
8. **Nem tekinthető igazoltnak az, amit az AI állít.** Az AI-ellenőrzés javaslat és bizonyosság; kritikus történeti változás és referenciafrissítés mindig felhasználói jóváhagyás.
9. **Működés adatbázis nélkül** (DATA-PG R3): a szerkesztő, a mentés és az A/B réteg PG nélkül fut; a C/D réteg érthető üzenettel kikapcsol.

### 5.2 Rétegek és közös szolgáltatások

```
Qt6 "Producer" munkaterület (python/cfa4_qt/)  ── csak cfa4-cli serve-en át
  ├─ Recipes   ├─ Production   ├─ Agent   └─ Story Continuity Studio
────────────────────────────────────────────────────────────────────
Rust motor (UI nélkül)
  Réteg D: Story Continuity   (Story/Character/Prop/Scene State, Reference Versions, Review & Repair)
  Réteg C: Agent Video        (Planner, Shot/Story Planner, Editor, QA, Variants, Composition, Coordinator)
  Réteg B: Production Gate    (állapotgép, GateRun, HumanReview, beat grid)
  Réteg A: Recipe & Motion    (schema, registry, parser, validator, mapping, preview, style)
  ── Közös szolgáltatások ──
  S1 Transaction & Approval Core   S2 Agent Platform    S3 Versioned Artifact Store
  S4 Timeline Adapter              S5 Review/QA Framework
────────────────────────────────────────────────────────────────────
Meglévő: tasks (ütemezés) · AI-réteg (modellek) · cfa4_audit · Event Fabric · Media Intelligence ·
         Timeline/Render/VfxGraph/TITLE-CREDITS · PostgreSQL-klaszter (cfa4)
```

### 5.3 Egységes adatmodell (vázlat)

| Objektum | Forrás | Tárolás | Megjegyzés |
|---|---|---|---|
| `Recipe`, `RecipeVersion`, `RecipeParameter`, `Style`, `UserRecipe`, `LicenseRecord`, `Provenance` | ShotCraft | projektfájl + felhasználói könyvtár | idő Tick; PG nem kell |
| `MotionProduction`, `ProductionStage`, `ProductionArtifact`, `GateRun`, `HumanReview` stb. | Motion Video Skill | projektfájl (+ `tasks` a futtatásokra) | az idővonal az igazságforrás; `EditSequenceLink` csak hivatkozás |
| `VersionedArtifact` (id, verzió, szülő, hash, `ApprovalStatus`) | közös S3 | mindhárom helyen | recept-, referencia-, artefaktum- és klipverzió közös alapja |
| `ApprovalRecord` (entity_type, entity_id, entity_version, státusz, döntő, indok) | S1 | PG `agent` + audit | státuszok: DRAFT, PENDING_REVIEW, APPROVED, REJECTED, SUPERSEDED, QUARANTINED |
| `AgentCapability`, `AgentRun`, `AgentEditTransaction`, `TaskGraph`, `EditorialPlan`, `VideoQAReport` | AVS + Story | PG `agent` (+ `tasks`) | |
| `StoryState`, `StoryEvent`, `CharacterIdentity`, `CharacterAppearanceState`, `PropState`, `SceneState`, `ReferenceVersion`, `GenerationSpec`, `ClipVersion`, `ReviewReport`, `RepairProposal`, `TimelineBinding` | Story | PG `story`; jóváhagyott pillanatkép a projektfájlban (D-11) | |

**Időmodell:** minden `Tick` (R5.10); a `Story Time` egy sorrendi érvényességi intervallum, amelyet a Timeline Time-hoz a `TimelineBinding` rendel; naptári idő csak `chrono`-val.

---

## 6. Egységes fázisterv és függőségek

Minden fázis külön jóváhagyás után indul, külön PR(ok)ban (R1.6), külön szálon a saját projektjén belül (R1.3), és csak az átvételi feltételek teljesülésével „kész” (VISION §2.5: bizonyíték, nem állítás).

```
F0 ─► F1 ─► F2 ─► F3 ─► F4 ─► F5 ─┬─► F6a/b/c (átmenet, tipográfia, stílus)
                                   └─► F7 (SFX)  [licenc-audit után]
                         F4 ─► F8 (Gate Engine, B)
          F4 + F8 + DATA-PG PG-1/PG-2 + AI-réteg ─► F9 (Ágens-platform)
          F9 ─► F10 (Story-állapotréteg) ─► F11 (Generálás, review, javítás)
          F9 + F11 ─► F12 (Szerkesztői intelligencia) ─► F13 (Szerkesztő ügynök, variáns, QA, kompozíció)
          F9 + F11 + F13 ─► F14 (Többügynökös koordinátor + Story Studio) ─► F15 (Release-kapu)
```

**Párhuzamosíthatóság (a gazda ütemezésében):** az F10 adatrétege az F5–F8-cal párhuzamosan indulhat, amint a DATA-PG PG-1/PG-2 fázisa kész és István jóváhagyta; az F12 tervező-ügynökei az F11-gyel párhuzamosan, ha az F9 kész.

### F0 – Capability audit, donor-inventory, licenc, szerződések (csak dokumentum és audit)
- **Feladat:**
  (a) kódszintű leltár a 4. szakasz minden függőségéről (kód / terv / nincs): Event Fabric, Skill Registry, Agent Runtime, AI-réteg, `tasks`, `cfa4_audit`, Media Intelligence, Timeline adapter pontok; különösen: létezik-e a PG-meghajtó és a `cfa4-store`;
  (b) donor-inventory: ShotCraft (152 recept / 209 stílus / SFX 149/16 – számok ellenőrzése), Motion Video Skill, AVS P1-donorok, StateWeaver (csak publikus leírási szinten, a kód olvasása nélkül; licenc-ellenőrzés a LICENSE fájlból);
  (b2) **MoviePy** (MIT, 2.2.0) mint elvi donor, a kód átvétele nélkül: ismétlődés- és hurokpont-keresés (`FramesMatches`, `find_video_period`, `find_audio_period`); a MoviePy termékfüggőségként kizárva (közvetlen FFmpeg-hívás, 8 bites képkockák, `CFA4-RENDER-INTEGRATION-PLAN-001` MQ-1 FAIL); a többi effektje a CFA4-ben már megvan vagy triviális kompozíció (F0 ellenőrzi a hatáskatalógus teljes átnézésével is);
  (c) licencmátrix recept / asset / SFX / betűtípus / modell szerint;
  (d) átfedési jelentés a VFX-001, TITLE-CREDITS, MEDIA-INTELLIGENCE, SKILLEVALUATOR, BacklotHub, DATA-PG/TASKSTORE gazdáknak (R1.4);
  (e) **szerződések** (csak dokumentum): S1–S5 interfészek, a közös `ApprovalStatus`, `VersionedArtifact`, eseményszerződés, `story`/`agent` sémajavaslat (a DATA-PG módosításának kérésével, D-18), a Timeline Adapter deklarált interfésze;
  (f) a Story E2E-01…07 és AC-01…18 megfeleltetése a fázisokhoz;
  (g) **a 14. szakasz halasztott-tétel nyilvántartásának átvétele és az átfedési jegyek (H-4, H-6…H-8) tényleges kiadása**: az F0 nem zárható, amíg minden jegy ki nincs adva és a nyilvántartás minden sorának van gazdája és feltétele.
- **Kimenet:** Donor Audit Report, Inventory-k, License Matrix, Capability Gap Matrix, Compatibility Report, Contract Pack (S1–S5).
- **Átvétel:** minden donor-elem nyilvántartott (az AVS P1-donorok leltára és licenc-kapuja: F0 4. rész, H-19; a donor-számok, pl. 152 recept / 209 stílus / SFX 149/16, „nem igazolt” státuszban nyilvántartva, mert a donor-repók nem elérhetők; István 2026-12-05-én ezt az F0 lezárását nem akadályozó állapotként elfogadta); ismeretlen licencű elem kizárva; a szerződések összhangban a meglévő interfészekkel; minden „meglévő”-ként feltételezett függőség státusza igazolt.

### F1 – Recept-séma, registry, parser, validator (A; Rust, UI nélkül)
Deklaratív séma, verziózás (S3 `VersionedArtifact`), keresőindex, duplikátum-felismerés, hibaosztályokkal parser/validator, méret- és mélységkorlát, path-traversal/symlink védelem. **Átvétel:** érvényes recept importálható, hibás elutasítva, a motor UI nélkül fut, fuzz-teszt a parserre, hiba nem sérti a registryt.
**Kiegészítés (16. szakasz, H-21):** G-8 determinizmus-lint (a recept-validátor ellenőrzi, hogy minden kocka a `Tick`-időből újraszámolható); G-5 `UserRecipe` paraméterezhető, szerkesztési munkafolyamatból menthető.

### F2 – Motion primitívek leképezése a meglévő rendszerre (A)
Pozíció, skála, forgatás, opacitás, horgony, útvonal, maszk, réteg, 2.5D mélység, easing, motion blur, szövegmozgás; csak a hiányzó primitív készül (C-6). **Opcionális elem (MoviePy-elv):** automatikus ismétlődés- és hurokpont-felismerés a hurkolt receptekhez, saját Rust-megvalósítással (képkocka-hasonlóság háromszög-egyenlőtlenséges kizárással, hang-energiaburkoló autokorrelációja); külön jóváhagyás után, a recept-séma `loop` paraméterének bemeneteként. **Átvétel:** natív formában leírható, dokumentált mapping, golden-képes teszt az easingre és az útvonalra, a donor runtime-ra semmi nem támaszkodik.

### F3 – Előnézet és cache (A)
Draft/Standard/HQ/Frame, A/B-összevetés, adaptív minőség, becsült idő, determinisztikus cache-érvénytelenítés. **Átvétel:** gyenge GPU-n és CPU-n is elérhető (draft); előnézeti hiba nem dönti le a motort (R2.5).

### F4 – Közös tranzakció- és jóváhagyási mag + Idővonal-adapter (S1, S4)
- **S1:** az **E1** (`plan.prepare/commit/discard`, revízióhoz kötött, egy visszavonási lépés) megvalósítására épül; ha az E1 még nem kész, az F4 előfeltétele (nem építjük újra). Ehhez adjuk: `ApprovalRecord` és a hat jóváhagyási állapot, jóváhagyott verzió nem írható felül, kritikus változás felhasználói jóváhagyást kér; **review-alap és Tack** (13. szakasz, W-1), **munkamenet-szerződés** (W-2).
- **S4:** egy deklarált Timeline Adapter interfész (új klip, klipverzió-összehasonlítás, előnézet, jóváhagyott beillesztés, hivatkozás visszakeresése); alkalmazási módok: csere, hozzáfűzés, keverés, új réteg, beágyazott csoport; védett kulcskockák.
- **Átvétel:** natív szerkeszthető objektumok, undo/redo egy lépésben, projektmentés és újratöltés (régi projektek változatlanul nyílnak, additív sémaverzió), forrásmédia változatlan (hash-teszt), a Timeline soha nem kap jóváhagyatlan eredményt.
**Kiegészítés (16. szakasz, H-21):** G-2 jóváhagyási kapu kontaktlappal: jelenetenként felvételek, prompt, költség, minőségi pont (a kapu-mag adatmezői).

### F5 – Qt6 Recipe Browser (A)
Kereső, szűrők, előnézeti panel, paraméter-inspektor, Apply; i18n (`i18n/*.tsv`, R5.8); automation id; `--smoke --screenshot` ellenőrzés. **Átvétel:** keresés–előnézet–alkalmazás a felületről, UI-hiba nem okoz motorösszeomlást.
**Kiegészítés (16. szakasz, H-21):** G-11 recept-forrás nézet élő előnézettel (a recept-séma a nyelv; új nyelv nincs).

### F6a/b/c – Átmenet, tipográfia, stílus (külön jóváhagyás mindhárom)
F6a átmenet; F6b tipográfia (TITLE-CREDITS C-fázisai után, `CFA4_FONTS_DIR`, nincs új betűfájl); F6c stílus (209 stílus az inventory alapján; a stílus-csomag formátuma a WeftCut ADR 0126 mintájára, 13. szakasz W-5).
**Kiegészítés (16. szakasz, H-21):** G-9 adatvezérelt diagram-/térkép-receptek és előadó-módos diasor (a VFX-001 gazdájával egyeztetve, R1.4); G-10 stílus-leírás kinyerése referenciából (F6c).

### F7 – SFX integráció
Licenc-audit után, a meglévő Audio Tools használatával; csak licencelt hang érhető el; nincs commitolt hang (R6.4).

### F8 – Production Gate Engine (B) + Production Workspace
Motion Video Skill állapotgép és hét szakasz (REF → STORY → CHARACTER → KEYFRAMES → CLIPS → AUDIO → EDIT/FINAL), BLOCK→FIX→RECHECK, artefaktum-érvénytelenítés revízió+hash alapján, beat grid mint metaadat (opcionális bemenet: a hang ismétlődési periódusa az F2 hang-autokorrelációs felismeréséből), FINAL emberi review nélkül nem lehet teljes PASS, új szabályok OBSERVE módban indulnak. A gate-eredmény az S1 `ApprovalRecord` bemenete; a QA az S5 keretrendszer első plugin-készlete. **WeftCut-elemek (13. szakasz):** a szakaszok zárt szókincse és megfigyelt jelzései, három kör után Tack (W-4), valamint a „csak helyes válasszal rendelkező szabályok” audittáblája (W-3). Provider nélkül is fut (`WAITING_FOR_MEDIA`, nem hamis PASS). **Átvétel:** Motion Video Skill AC-01…AC-22, különösen AC-14, AC-19, AC-22.
**Kiegészítés (16. szakasz, H-21, H-22):** a Production Workspace nézet neve **Production Board**; G-2 kontaktlap-kapu; G-7 minőségi ellenőrzések (tempó-eloszlás, „diavetítés-kockázat”, ismétlődő variáns, forrásmédia-felülvizsgálat) OBSERVE módban (H-17).

### F9 – Ágens-platform (S2) – az AI-rétegek közös alapja
- Capability-regiszter (Skill Registry kiterjesztése, nem új tár) a Story-modell mezőivel; donor-intake csak a kész SkillEvaluator-szinteken át.
- Ügynök-futtató: jogosultságmodell (fájl, hálózat, folyamat, hitelesítő adat, projekt, eszköz), allowlist, token/futási keret, retry-limit, időkorlát, fail-closed, projekt-izoláció, prompt-injection-védelem (generált tartalom sosem utasítás), megszakítás, karantén.
- `TaskGraph` + checkpoint a `tasks` sémán; ügynök-műveletek az F4 tranzakcióján; `AgentRun` auditja `cfa4_audit`-ba, közös eseménysémával az Event Fabricben.
- PG: új `agent` séma és szerep (D-18), UUIDv7, optimista konkurenciakezelés, DB nélküli kikapcsolás érthető üzenettel.
- **Előfeltétel:** AI-réteg és modellkezelés kód szinten, `tasks` (DATA-PG PG-2), Event Fabric vagy kimenőtár, PG-meghajtó döntés (S-7). Ha bármelyik nincs, az F9 vár.
- **WeftCut-elemek (13. szakasz, D-25):** egy CFA4-ügynökskill (verzió = alkalmazásverzió, MCP-n is kiszolgálva), MCP-konvenciók (nincs néma kimenet, az időalap a névben, egy ige egy erőforráson, az átnevezés törés), a skill neveit az MCP-katalógussal összevető teszt, a projektmappa mint ügynöki munkakönyvtár (W-6, W-8, W-11); az E6 (kis MCP-felület) mellé.
- **Átvétel:** egy ügynök sem lát más projektet, nem módosít jóváhagyott állapotot, korlát elérésekor leáll és értesít; minden futás visszakövethető.
**Kiegészítés (16. szakasz, H-21):** G-6 `PipelineTemplate` adat (gyártási típusok mint `TaskGraph`-sablonok).

### F10 – Story-állapotréteg (D, adat és követők)
Story State Engine (állapotátmenet, esemény, érvényességi intervallum, ütközés-detektálás, visszatérés korábbi állapotra, öröklés), Character Identity + Appearance State, Prop State, Scene/Location State, **Reference Version Manager** (S3-ra: hash, szülő, jóváhagyás, diff, jóváhagyott referencia nem írható felül, korábbi jelenet újragenerálása a történeti időben érvényes referenciával), Timeline State Binding (Tick-alapú idők), PG `story` séma, `cfa4_audit`. A kötelező invariánsok (Story §3.5) tesztelve.
**Átvétel:** Story AC-01…AC-05, AC-12 részben; E2E-02/03 adatszinten (ruházati, kellékállapot-váltás).

### F11 – Generálás, review és javítás (D, AI)
Provider Adapter az AI-rétegen át (helyi providerek; felhős kikapcsolva, D-12), `GenerationSpec`, generálási feladat-állapotgép (`tasks.kind = ai-video`), Review Pipeline az S5-ön (Media Integrity → Visual Quality → Character → Prop → Scene → Story State; eredmény PASS / WARNING / REVIEW_REQUIRED / FAIL / NOT_EVALUATED, a modelleredmény nem bizonyíték), RepairProposal, célzott újragenerálás, **Repair Loop Limit** (kör, token, költség, idő, automatikus megszakítás, felhasználói döntés), checkpointok, hibakezelés és helyreállítás.
**Átvétel:** Story AC-06, AC-07, AC-10, AC-11; E2E-04, E2E-05, E2E-06.

### F12 – Szerkesztői intelligencia (C)
AVS-01 (tervező, Director-feladatokkal), AVS-04 + ShotCraft AI Shot Planner + Story Shot Planner (**egy** Shot Planner ügynök), AVS-05 (ritmus, narratíva), AVS-08 (script→videó a Voice Studio/Audio Tools/felirat használatával; BacklotHub-határ S-8), AVS-10 (B-roll; Media Intelligence elsődleges), AVS-06/07 (RecipePlan; csak a Recipe Engine-t használja, előnézetet ad, az Apply a felhasználóé). **Átvétel:** brief → plan → scene → shot → recipe → előnézet → jóváhagyás → idővonal; AI nélkül az A/B réteg teljes.
**Kiegészítés (16. szakasz, H-21):** G-1 `ReferenceAnalysis` → `EditorialPlan` és **költség-/időbecslés-kapu generálás előtt**; G-4 beszéd-nyers vágás javaslat (töltelékszó, akadozás, ismétlés; alkalmazás S1-en át); G-10 stílus kinyerése.

### F13 – Szerkesztő ügynök, variánsok, QA, kompozíció (C)
AVS-03 (vágási javaslatok, igazítás beszédhez, redundancia; a redundancia-felismerés opcionálisan használhatja az F2 ismétlődés-keresését), AVS-09 (variánsok ágként, az eredeti idővonal megőrzése), AVS-11 (editorial QA az S5-ön, javítás csak engedéllyel; az audit a W-3 szerinti szabálytáblával, a lejátszófej-környezet a W-7 szerint), AVS-12 (kompatibilitás, függőségek, redundáns skillek párhuzamos futásának tiltása). **Átvétel:** AVS AC-11…AC-13, AC-20; az ügynök a projektet jóváhagyás nélkül soha nem módosítja.
**Kiegészítés (16. szakasz, H-21):** G-5 szerkesztési munkafolyamat mentése újrafelhasználható sablonként (média cseréje, tömeges gyártás); G-6 gyártási típus sablonok; G-7 ellenőrzések.

### F14 – Többügynökös koordinátor és Story Continuity Studio (D + Qt6)
Koordinátor az `TaskGraph` fölött (Director → Story/Shot Planner → Asset Agent → Generation Agent → Review Agent → Repair Agent), Qt6-panelek: Story Overview, Story State Editor, Character/Prop/Scene Continuity, Reference Manager, Agents, Clip Review, Repair Queue, Approval Center, Scheduler nézet (a `tasks` sorra), Timeline Inspector (külön inspector panel, a Timeline nem túlterhelt). **Átvétel:** Story AC-08, AC-09, AC-13, AC-14, AC-17; E2E-01, E2E-07; UI-tesztek.
**Kiegészítés (16. szakasz, H-21):** G-3 futás-visszajátszás az audit- és átmenetnaplóból (Production Board).

### F15 – Minőség-, teljesítmény-, biztonság- és licenckapu
Unit/integrációs/UI/E2E tesztek (Story §19), PG-integritás, biztonsági tesztek (ügynök-izoláció, prompt injection, hitelesítő adat, karantén), teljesítmény (draft/standard/HQ, VRAM-szűk, CPU-only A/B), stabilitás (hibás recept, hiányzó asset, provider-hiba, cache-sérülés, DB-kiesés), License Gate (source és binary), Ubuntu 26.04 amd64 validáció, Final Acceptance Report. **A halasztott-tétel nyilvántartás (14. szakasz) minden sora lezárt vagy indokolt, jóváhagyott kivétel; nyitott sorral a Final Acceptance Report nem adható ki.** Az ügynöki képességeket a szkriptelt ügynök-tesztsor mérje (E5; WeftCut bench-minta, W-10). Bizonyíték: szűretlen naplók (R6.3), `cargo xtask ci`, `cargo test --workspace --exclude cfa4-ui --release`, `ruff`, `mypy`, `pytest`, `cfa4-doctor --strict`. Kihagyott fizikai teszt: sor a `deferred-physical-tests.md`-be (R1.15).
**Kiegészítés (16. szakasz, H-19):** licenckapu: OpenMontage (AGPL) és Hypit (korlátozó licenc) kódja nem szerepelhet a CFA4 fájljaiban; az átvett-kód nyilvántartás (R3.1) ezekre üres.

### Régi → új fázis megfeleltetés

| Első egyesített terv | Ez a terv |
|---|---|
| F0 | F0 (kibővítve a Story-donorral és a szerződésekkel) |
| F1–F3 | F1–F3 |
| F4 | F4 (+ S1 jóváhagyási mag) |
| F5, F6a/b/c, F7 | F5, F6a/b/c, F7 |
| F8 | F8 |
| F9 | F9 (+ Story Capability Model, `agent` séma) |
| F10 | F12 |
| F11 | F13 |
| F12 | F15 |
| – (új) | F10, F11, F14 (Story Continuity) |

---

## 7. Egységes PostgreSQL-javaslat (csak a C és D réteg; az A és B réteg PG-mentes)

Két új séma a meglévő `cfa4` klaszterben, modulonként saját szerepkörrel (ADR-0006 2. kiegészítés), UUIDv7, `timestamptz`, optimista konkurenciakezelés, atomi állapotátmenetek. A DATA-PG sématérképét (§4.2) ehhez módosítani kell (D-18). A Story-spec 31 táblája így oszlik meg:

| Séma | Tábla (javaslat) | Megjegyzés |
|---|---|---|
| `agent` | `agent_capability`, `agent_run`, `approval_record`, `task_graph` (+ `task_graph_node`), `skill_intake_result` | közös AVS+Story; a feladatok állapota a `tasks`-ban, nem itt |
| `story` | `story_project`, `story_version`, `story_state`, `story_event`, `story_state_transition` | |
| `story` | `story_scene`, `story_scene_version`, `story_location`, `location_state_version` | |
| `story` | `story_character`, `character_identity_version`, `character_appearance_state`, `story_prop`, `prop_state_version` | |
| `story` | `reference_version`, `story_asset`, `story_asset_reference` | a vektorkeresés az `mi` sémán át (pgvector); nincs saját index |
| `story` | `generation_spec`, `generated_clip`, `clip_version`, `clip_review`, `clip_review_issue`, `repair_proposal`, `timeline_binding` | `generation_task` és `repair_task` = `tasks.task` típus; `production_cost_record` = `tasks`/`ai` rekordok |

Indexek: `story_time`, asset ID, state version, approval status (Story §14.2). Projekt-szintű izoláció sor-szinten (`project_id`). Az `approval_record` és az `agent_run` mellett az auditsor ugyanabban a tranzakcióban kerül a `cfa4_audit`-ba. **A projektfájl** tartalmazza a hivatkozásokat (UUID + hash) és a jóváhagyott `StoryState` pillanatképét, így DB nélkül is megnyílik és az idővonal lejátszható.

---

## 8. Biztonság és licenc

- **Import:** nincs automatikus szkriptfuttatás, függőség-telepítés, modell- vagy donor-letöltés; Node/npm/Remotion/React/böngésző nem része a terméknek.
- **Donor-tartalom = adat** (VISION §5). A donor-skill kódját a termék nem futtatja.
- **StateWeaver:** csak elvi referencia; kód, prompt, dokumentációs szöveg nem kerül át; a licencet a repó LICENSE fájljából F0-ban ellenőrizzük (az NC-licenc összeegyeztethetetlen a GPL-3.0-or-later-rel, R3.2). A megvalósítás saját adatmodell, saját Rust-kód, saját Qt6-felület.
- **Licenc:** GPL-3.0-or-later (R3.1); MIT/Apache/BSD/CC0 elfogadható; GPL-2.0-only, AGPL, NC, egyedi vagy hiányzó licenc nem kerül a kódba (R3.2); függőség: `cargo deny check licenses`. Recept-adat és asset külön licencsor (R4.2).
- **Adat:** a felhasználói adat nem kerül külső szerverre automatikusan; felhős provider csak D-12 szerinti döntés után, kifejezett engedéllyel, a felhasználó látja, mi megy ki, hová, milyen költséggel.
- **Ügynök-izoláció:** projekt-izoláció, eszköz-allowlist, hitelesítő adat elkülönítve, audit minden műveletről, generált szöveg/metaadat soha nem utasítás, karantén gyanús eredményre.
- **Hibatűrés:** minden bemenet ellenséges; minden összeomlás-javításhoz regressziós teszt (R2.6); háttérmunka `catch_unwind` alatt (R2.5).

---

## 9. Kockázatok

| Kockázat | Hatás | Mitigáció |
|---|---|---|
| A donor-számok (152/209/149) nem igazak | Hamis hatókör | F0 inventory a kapu |
| A „meglévő” komponensek (Event Fabric, Agent Runtime, Skill Registry, AI-réteg, `tasks`) csak terv szintűek | Az F9 nem indulhat | F0 capability audit; F9 előfeltétel; A/B réteg ettől független |
| PG-meghajtó (Rust) még nincs eldöntve | Az `agent`/`story` réteg nem indulhat | S-7: az első Rust-író kapun dől el; F9 várakozik |
| A felhős-provider kérdés (VISION §8) nyitott | Story-funkciók korlátozottak | D-12: helyi providerekkel indulunk |
| Az erőforrás-hatóság terve hiányzik (Q1) | Költség-/VRAM-keret nem érvényesíthető központilag | D-16: ügynök-futtató szintű keret; az átadás nyilvántartva: H-4 |
| StateWeaver-licenc NC | Licencsértés | tiszta szoba, nincs donor-kód; F0 ellenőrzés |
| Átfedés VFX-001, TITLE-CREDITS, BacklotHub, MEDIA-INTELLIGENCE felé | Párhuzamos rendszer, R1.4 sértés | F0 átfedési jelentés; a döntés a tulajdonosé és a gazdáé |
| Az MI-határ (12 GB GPU) kizárja a gyengébb gépeket | C/D funkciók nem érhetők el | A/B teljes AI nélkül; világos állapotüzenet |
| Túlzott bizalom az AI-review-ban | Rejtett hibák | REVIEW_REQUIRED, emberi jóváhagyás, nem igazolt ≠ PASS |
| Sok párhuzamos PR (R1.11) | Torlódás | fázisonként egy téma, a gazda ütemezésében |
| Közös szolgáltatás (S1–S5) torzulása négy használótól | Szerkezeti romlás | F0 Contract Pack; az F4 szerződése a közös; a C/D csak kliens |
| Az S1 átfedése az E1/E2/E5/E6-tal (`open-editors-parity`) | Második tranzakciós/ág-rendszer, R1.4 sértés | S1 = E1 megvalósítása; átfedési jegy az E-sorozat gazdájának (D-27); az F4 az E1-re vár |
| WeftCut-ötletek átvétele kód nélkül, de elavuló forrással | Hibás feltevés | F0 újraellenőrzi a WeftCut-forrást a rögzített commiton (`e1cc72b`); a küszöbértékek kezdeti, mérésig nem igazolt értékek |
| Hosszú generálás / VRAM-hiány | UX-romlás | `tasks` sor, becslés, ütemezés, checkpoint, újraindítás |

---

## 10. Döntések

Minden sor **ELDÖNTVE**: a D-1…D-20 sorokat István 2026-12-04-én fogadta el, a D-21…D-27 sorokat (WeftCut-kiegészítés) a terv egészének jóváhagyásával, 2026-12-05-én. A döntések kötelezőek a terv szövegében. A döntések kötelezőek a terv szövegében; módosításukra a tervmódosítás szabálya vonatkozik (`coordination.md` §2.10). A döntések elfogadása nem a terv jóváhagyása (R1.2a): lásd a szakasz végét.

### 10.1 Örökölt döntések (D-1…D-10)

| Kód | Kérdés | Állapot | Döntés |
|---|---|---|---|
| D-1 | Donor skillek: adatként, vagy izolált kódként a termékben? | **ELDÖNTVE** | Adatként; a futtatásos értékelés csak `cfa4_devtools`-ban |
| **D-2′** | Hol tárolódik az adat? (**módosítva**) | **ELDÖNTVE** | A/B réteg: projektfájl + felhasználói könyvtár. C/D réteg: PG `agent` és `story` séma + a projektfájlban hivatkozás és jóváhagyott pillanatkép |
| D-3 | CPU-only elv hatóköre | **ELDÖNTVE** | A/B réteg; az AI a VISION §5 határán belül |
| D-4 | Motion Primitive Layer és VFX-001 | **ELDÖNTVE** | Leképező réteg, nem második motor |
| D-5 | Producer munkaterület a Qt6-ban | **ELDÖNTVE** | Egy munkaterület négy panelcsoporttal; külön indítható mód: H-2 (az F5 kilépő feltétele) |
| D-6 | Mely donorok kerülnek az F0 inventoryba | **ELDÖNTVE** | P1: ShotCraft, Motion Video Skill, OpenStoryline, HyperFrames, OpenMontage, Hypit, motion-skills; + StateWeaver csak elvi szinten; + MoviePy mint elvi donor (F0 b2) |
| D-7 | Az AI Shot Planner és a C réteg ütemezése | **ELDÖNTVE** | A Recipe Engine (F1–F6) és az ügynök-platform (F9) stabilizálása után |
| D-8 | Valódi 3D-kamerás receptek | **ELDÖNTVE** | „Nem kompatibilis” státusz az inventoryban; nyilvántartva: H-1 (feloldás a VISION §8 döntéséig) |
| D-9 | Remotion/HyperFrames mint opcionális backend | **ELDÖNTVE** | Nem része a tervnek; a döntés nyilvántartva: H-3 |
| D-10 | A terv útja a repóba (`docs/plans/`, `coordination.md` §2.11) | **ELDÖNTVE** | Md-fájl jóváhagyásra, PR nélkül. A repóba vitel módja és ideje: István döntése |

### 10.2 Új döntések (a Story spec és az egyesítés miatt)

| Kód | Kérdés | Állapot | Döntés |
|---|---|---|---|
| **D-11** | A Story-állapot forrása: PG, projektfájl, vagy mindkettő? | **ELDÖNTVE** | PG a történet, audit és keresés forrása; a projektfájl a hivatkozásokat és a jóváhagyott állapot pillanatképét tartalmazza, így a projekt PG nélkül is megnyílik (DATA-PG R3) |
| **D-12** | Külső (felhős) videógenerátor-provider (Story §16) | **ELDÖNTVE** | Első kiadás: csak helyi provider; a felhős provider kikapcsolva, amíg István a VISION §8-at el nem dönti; az adapter absztrakt marad |
| **D-13** | StateWeaver mint donor | **ELDÖNTVE** | Tiszta szoba: a szál nem olvassa a donor kódját és promptjait; F0-ban a LICENSE ellenőrzése; csak az elvek, saját adatmodell |
| **D-14** | Viszony a BacklotHubhoz (script breakdown G2-22, review/approval G2-13) | **ELDÖNTVE** | Külön marad: a BacklotHub a produkciókezelés, a Story/Agent a szerkesztőn belüli AI-gyártás; átfedési jegy a gazdának (R1.4) |
| **D-15** | Egy közös jóváhagyási állapotgép (S1) vagy négy külön | **ELDÖNTVE** | Egy közös (6 állapot); a Motion-kapu eredményei külön, bemenetként |
| **D-16** | Erőforrás- és költségkorlát központi hatósága (Event Fabric Q1/E1) | **ELDÖNTVE** | Addig az ügynök-futtató érvényesíti; a `tasks` sor az ütemező; az erőforrás-hatóság tervének kérése nyilvántartva: H-4 |
| **D-17** | Ügynök-szerepek összevonása (egy Shot Planner, egy Review Agent) | **ELDÖNTVE** | Egyesítve (2.2 O-3), a Story-szerepnevek aliasként megmaradnak |
| **D-18** | Új PG-sémák (`story`, `agent`) és a DATA-PG sématérképének módosítása | **ELDÖNTVE** | A módosítás külön, kis lépésben, a DATA-PG gazdájánál indul, az F9-es kapu előtt |
| **D-19** | Fázis-tulajdon és ütemezés (R1.3): a négy réteg külön „projekt”-e? | **ELDÖNTVE** | A+B+S1/S4 egy projekt, C+S2 egy, D egy; a gazda ütemez, a rétegek közötti átfedést a gazda dönti el |
| **D-20** | Mikortól fut párhuzamosan az F10 az F5–F8-cal? | **ELDÖNTVE** | A DATA-PG PG-1/PG-2 elkészülte és külön jóváhagyás után |
| **D-21** | WeftCut review-szerződés (baseline, egészben elfogadás/visszaállítás, Tack) az E1 fölött | **ELDÖNTVE** | Javaslat: igen, az F4-ben, az E1 kiegészítéseként; a Tack nem projekttartalom (a projekt megnyitásához kötött review-állapot, nincs a projektfájlban); a naplózás az audit dolga |
| **D-22** | A „csak helyes válasszal rendelkező szabályok” audittábla (W-3) az AVS-11/F8 alapja | **ELDÖNTVE** | Javaslat: igen; a WeftCut-küszöbök (pl. cím ≥ 3 s, alsó harmad ≥ 4 s, felirat ≤ 42 karakter/sor, ≤ 2 sor, cue 1,2–6 s, A-roll klip ≥ 1 s, címbiztos terület 90 %) csak kezdeti, nem igazolt értékek; a CFA4 saját méréséig nem kötelezők |
| **D-23** | Stílus-csomag formátum (STYLE/TASTE, hash-azonosság, projektbe gyűjtés, „példa, nem sablon”) az F6c-ben | **ELDÖNTVE** | Javaslat: igen, saját formátum; a WeftCut-kompatibilitás nem cél |
| **D-24** | Recept-szókincs (zárt szakaszkészlet, megfigyelt jelzések, legfeljebb három kör, utána Tack) az AVS-02/F8 workflow-ban | **ELDÖNTVE** | Javaslat: igen; illeszkedik a Story Repair Loop Limithez |
| **D-25** | CFA4-ügynökskill és MCP-konvenciók (W-6, W-11) az E6 mellé | **ELDÖNTVE** | Javaslat: igen; az időnevek `t_*` (idővonal), `src_*` (forrás), `local_*` (réteg-lokális) Tickben |
| **D-26** | Ügynök által írt mozgás („code as motion”) a CFA4-ben | **ELDÖNTVE** | Javaslat: az első kiadásban nincs; a WeftCut Motifs kizárva (C-19); opcionális változata nyilvántartva: H-5 (döntés az F12 kezdete előtt), a CFX-kifejezésnyelvre és a VfxGraphra épülő, deklaratív, determinisztikus authoring, könyvtárba csak felhasználói jóváhagyással; a döntés az F12 előtt |
| **D-27** | Átfedési jegyek az `open-editors-parity` E-sorozat gazdájának (E1, E2, E5, E6, E15) | **ELDÖNTVE** | Javaslat: igen; S1 = E1, AVS-09 = E2, MI-tesztsor = E5; az F4 az E1-re vár; a gazda és István döntése végleges (R1.4) |

A MoviePy-kiegészítés (elvi donor, termékfüggőség nélkül; opcionális ismétlődés-/hurokpont-keresés az F2-ben, bemenet az F13-nak és az F8-nak) szintén elfogadva, 2026-12-04, és a D-6 sorába, valamint az F0/F2/F8/F13 szövegébe be van építve.

**Jóváhagyva (2026-12-05):** a terv egésze. **Még nincs jóváhagyva:** az F0 indítása; ehhez külön „F0 mehet” kell (`AGENTS.md` R1.1, R1.2a). Addig fejlesztés nem indul, és PR nem készül.

---

## 11. Összevont elfogadási kritériumok

| Spec | Elfogadás | Fázis |
|---|---|---|
| ShotCraft DoD (36 pont) | inventory-ellenőrzött számok, schema/registry/parser/validator, preview, adapter, undo/redo, védett kulcskockák, transition/typography/style/SFX, user recipe, AI opcionális, mentés/betöltés, teljesítmény-/biztonság-/licenckapu | F0–F7, F15 |
| Motion Video Skill AC-01…22 | kapuk, szakaszok, QA, emberi review | F8 |
| AVS AC-01…20 | AC-01, 02, 19 (F0); AC-03…06, 14, 15 (F9); AC-07…10, 16 (F12); AC-11…13, 20 (F13); AC-17, 18 (F15) | F0, F9, F12, F13, F15 |
| Story AC-01…05 (állapot, referencia) | strukturált, verziózott állapot; karakter-, kellék-, helyszínkövetés; referenciaverziók | F10 |
| Story AC-06, 07, 10, 11 | review, javítás, Model Manager, Scheduler | F11 |
| Story AC-08, 09 | Approval Gate, Timeline Adapter | F4 (mag), F14 |
| Story AC-12 | PostgreSQL | F9, F10 |
| Story AC-13, 14 | audit, biztonság | F9, F14, F15 |
| Story AC-15…18 | licenc, platform, natív integráció, nincs automatikus modelltelepítés | F0, F15 |
| Story E2E-01…07 | karakterazonosság, ruházatváltás, kellékállapot, hibás klip javítása, provider hiba, repair loop limit, timeline | E2E-02/03: F10; E2E-04/05/06: F11; E2E-01/07: F14 |
| WeftCut-elemek (W-1…W-12) | amelyik D-21…D-26 szerint elfogadott: a megfelelő fázis átvételi feltételében szerepel (F4, F6c, F8, F9, F13, F15) | F4, F6, F8, F9, F13, F15 |
| **Közös** | egyetlen PR sem olvad be gazdai jóváhagyás nélkül (R1.7); minden fázis saját jóváhagyott terv alapján; a végső „kész” csak szűretlen naplókkal alátámasztott Final Acceptance Reporttal | minden |

---

## 12. Folyamat (a repó szabályai szerint)

1. Ez a fájl a jóváhagyott (FINAL) terv. A D-döntések és a terv egésze jóváhagyva (2026-12-05); az F0 indításához külön „F0 mehet” kell.
2. Jóváhagyás után az F0 indul, **fázisonként** külön ágon (friss `main`-ből, R1.5), külön PR-ban (R1.6), `Munkamenet:` sorral és `Claude-Session:` commit-sorral (R1.9), kész állapotban „Ready for review”-ra jelölve (R1.12); a „Gazda: …” issue a beolvasztandó PR-okkal akkor készül, amikor lesznek ilyen PR-ok; a `main`-be nem olvasztunk (R1.7).
3. Kockázatos PR (ügynök-jogosultság, parser, séma, szabályfájl) esetén CodeRabbit-ellenőrzés (R1.13).
4. Tervmódosítás után a munka megáll a jóváhagyásig (`coordination.md` §2.10).
5. A 14. szakasz halasztott-tétel nyilvántartása kötelező kapu: az F0 és az F15 nem zárható nélküle.

*A terv nem állítja, hogy bármelyik fázis megkezdődött vagy elkészült.*

---

## 13. WeftCut: átvehető képességek és funkciók (2026-12-05)

**Donor:** <https://github.com/WeftCut/WeftCut>, commit `e1cc72b` (2026-12-05), **MIT** (`LICENSE`, © 2026 UncleChair). Az alkalmazás Electron/TypeScript + Rust (napi) asztali vágó, amelyet MI-ügynök MCP-n át vezérel. A csomagolt telepítő FFmpeg-binárisokat is szállít (LGPL megosztott könyvtárak és GPL-os parancssori eszközök); ez a CFA4-re nem vonatkozik, mert azokat nem vesszük át.

**Mit olvastam el, és mit nem:** végigolvastam a `README.md`-t, a `THIRD-PARTY-NOTICES.md`-t, a `docs/licensing.md`-t, a `skills/weftcut/` teljes tartalmát (`SKILL.md`, `craft/`, `recipes/`), az `docs/mcp.md` fejezetszerkezetét és az eszközök közti különbségtételek listáját, a `docs/features.md` fejezeteit, az ADR-ek közül a 0023, 0037, 0046, 0057, 0074, 0115, 0116, 0117, 0126, 0128, 0152 és 0156 számúakat. **Nem olvastam végig** a kb. 2700 forrásfájlt (`apps/`), a `native/` Rust-crate-eket, a `docs/motifs.md`, `data-model.md`, `render.md`, `preview.md`, `audio.md`, `captions.md` részleteit, a `bench/` futtatható tartalmát, és a legtöbb ADR-t (több mint 100 van). Ahol az alábbi sor ezekre támaszkodna, jelölöm. Az F0 ezeket a rögzített commiton ellenőrzi.

### 13.1 Átvehető képességek (elvi szinten, saját megvalósítással)

| Kód | WeftCut-képesség (forrás) | Átvétel a CFA4-ben | Fázis | Viszony az E-sorozathoz | Döntés |
|---|---|---|---|---|---|
| **W-1** | **Review az ügynöki munka után.** A *baseline* a felhasználó által utoljára elfogadott állapot; az *Approve all* ezt az állapotot teszi baseline-ná (nem naplóz), a *Revert all* a baseline-t állítja vissza egy visszavonási lépésként. Az egyes változtatások külön-külön jóváhagyását kipróbálták és elvetették (ADR 0115). A diff **entitás-azonosító szerint** hasonlít, okot (ripple, hordozó) nem következtet (ADR 0116). **Tack**: egy időtartományhoz kötött megjegyzés, kérdés vagy hiba; nem marker, nincs a projektben, nem exportálódik; *elavult*, ha a tartomány másként játszik, mint amikor létrejött, és követi a tartalmat (ADR 0117). | Az E1 terve (`plan.commit`) fölé kerül: baseline és diff az ügynöki munkamenetre, Tack mint a Review réteg, a felhasználó is hagyhat Tacket. A Story/Agent oldalon ez a RepairProposal és az Approval Center nézete. | F4, F9, F14 | E1 kiegészítése; az E2 (ág) mellett működhet | D-21 |
| **W-2** | **Munkamenet-szerződés.** Kötegelt feladat előtt `begin_agent_session` (ellenőrzőpont + a felhasználó visszavonásának zárolása), végén `end_agent_session`, hibánál is. Kis módosítás ceremónia nélkül. Egyidejű szerkesztésnél a commit elbukik, az ügynök újraolvas. A záró átadáskor az audit megtalált `hard`/`warning` hibákat visszaadja, és a munkamenet egyszer nyitva marad (ADR 0128). | Az E1 `plan.prepare/commit/discard` mellé: munkamenet-ellenőrzőpont, visszavonás-zár, átadási audit | F4, F9 | E1 | D-21 |
| **W-3** | **Audittábla (`check_composition`).** Csak helyes válasszal rendelkező szabályok kerülnek bele (elhelyezés, olvashatóság, stílusegyezés); sűrűség, kép/szöveg arány, animáció a felhasználó dolga. Szabályonként: azonosító, súlyosság (`hard`/`warning`/`review`), küszöb és irány, egysoros kérés, a mögötte álló megfigyelt hiba. A stílus csak szigoríthat, soha nem lazíthat. A host a komposíció és a stílus hash-ével emlékszik az utolsó eredményre. Az audit pixelt nem lát, ezért külön `render_frames`. A szabálytábla egyetlen forrásból generálja a skill-dokumentációt, és teszt őrzi az egyezést (ADR 0128; `craft/rules.md`). | AVS-11 (editorial QA) és a Motion-kapuk szabálytáblája. Kezdő szabályok (WeftCut): `title-hold` ≥ 3 s, `lower-third-hold` ≥ 4 s, `title-safe` 90 %, `caption-line-length` ≤ 42, `caption-lines` ≤ 2, `caption-cue-min` ≥ 1,2 s, `caption-cue-max` ≤ 6 s, `short-clip` ≥ 1 s, `text-pops`, `captions-covered`, `role-inconsistency`, `token-drift` | F8, F13 | az E14 (export utáni hang- és képellenőrzés) mellett | D-22 |
| **W-4** | **Recept-szókincs.** Egy recept zárt szakaszkészletből áll (`intake`, `plan`, `build`, `audit`, `look`, `critique`, `handoff`), sorrendben; a leállást megfigyelt jelzések döntik el (`audit.clean`, `critique.clear`, `user.confirmed`, `rounds`); az ügynök saját véleménye soha nem jelzés; három kör után a megmaradt hiba Tackké válik, és a jelentés megnevezi. | Az AVS-02 workflow és az F8 kapuk szakasz- és jelzésszókincse; a Story Repair Loop Limit ugyanez a mechanizmus | F8, F9 | – | D-24 |
| **W-5** | **Stílus-csomag.** A stílus egy könyvtár (`STYLE.md` + YAML-fejléc: `roles`, `motifs`, `tokens`, és próza), minden fájl egy SHA-256 azonosságba számít; a projekt `TASTE.md`-je `extends: stílus@hash`; az alkalmazás csak olvassa; az olvasás sosem bukik (hibás mező elhagyva, diagnosztikával); a tokenek csak létező paramétereket képeznek; a réteg a stílusban születik, nincs hozzá láncolva (`restyle` parancs); **a stílus példái nem sablon** (a bench szerint a példák lettek a modellek válaszai, ADR 0126). A betűtípus nincs csomagolva. | A ShotCraft stílus-katalógus (F6c) csomagformátuma; a projekt a használt stílust és betűtípust a saját mappájába gyűjti (a betűk R4.5 miatt nem a repóba) | F6c | – | D-23 |
| **W-6** | **Egy ügynökskill, verzió = alkalmazásverzió.** A skill csak azt tartalmazza, amit egy eszközleírás nem (etikett, kompozíció, folyamat); ha egy eszköz szerződését kell ismételni, az eszközleírás gyenge. Az `initialize` utasítások tíz sorosak és megnevezik a verziót; a skill MCP-n is kiszolgálható (`skill://`); egy konformanciateszt a skillben hivatkozott minden eszköz-, erőforrás- és promptnevet az MCP-katalógussal összevet. A szabályt a legalacsonyabb lépcsőre teszik: konstrukció → elutasítás → lint → skill-próza → emberi review. | CFA4-ügynökskill a `cfa4-cli mcp` felületéhez; ugyanez a szerkezet a donor-skillek SkillEvaluator-vizsgálatához (a skill adat, nem utasítás) | F9 | E6 | D-25 |
| **W-7** | **Lejátszófej-környezet.** A „itt”, „most”, „ez a rész” szavakat az ügynök a lejátszófej erőforrásából oldja fel: a megjelölt tartomány, ha van; különben a kijelölés; különben a lejátszófej alatti klip; lejátszás közben csak közelítés, megerősítést kér. | AVS-03 („felhasználói utasítás alapján meglévő edit módosítása”) bemenete | F13 | – | D-25 |
| **W-8** | **A projektmappa az ügynök munkakönyvtára.** Relatív útvonal a megnyitott projekt mappájából értendő; az ügynök megnézi, hogy a mappája a megnyitott projekt-e; a mappa fájljait csak eszköz módosítja (kivéve a stílusfájlt); a `Media/` fájlok sosem kerülnek átnevezésre; egy ismert fájl újraimportálása a meglévő rekordot adja. | A `.fcproj` projektmappa-szerződése az ügynöknek (R3/R6.4 szerint média nem kerül a repóba) | F9 | E13 (projektséma és `validate`) | D-25 |
| **W-9** | **Snittdetektálás: egy padlóbeolvasás és egy tiszta redukció.** Minden forrásra egyszer fut a padló-érzékenységű szkennelés, tartalom-hash szerint gyorsítótárazva; az érzékenység utólagos módosítása ingyenes, mert a redukció tiszta függvény. | A Media Intelligence jelenethatár-adatának javaslata (a CFA4 `scene_detect` megvan, részletes kódját nem vizsgáltam) | átadott jegy (MEDIA-INTELLIGENCE gazdája) | – | – (jegy) |
| **W-10** | **Ügynök-benchmark.** Rögzített feladatok, költség, audit és folyamatfutások mérése regressziós ellenőrzésként, a modell „önbecslése” sosem kilépési feltétel (ADR 0046, 0128; a `bench/` könyvtár szerkezetét láttam, a tartalmát nem). | Az E5 MI-tesztsor módszertana; az F15 ügynöki képességmérése | F15 | **E5** | – |
| **W-11** | **Nincs néma kimenet, az időalap a névben.** Amit egy írás nem tud alkalmazni, elutasítás (üres patch, figyelmen kívül hagyott argumentum, két kulcs egy képkockára); az olvasás, amely kevesebbet ad, a hiányt típusos mezőben jelzi. `t_*` idővonal, `src_*` forrás, `local_*` réteg-lokális. Egy ige egy erőforrásra (`update_*`, `delete_*`); az átnevezés törés, nincs alias (ADR 0074, 0156). | Az MCP-felület tervezési szabálya Tickekre (`cfa4_time::Tick`) | F9 | E6 | D-25 |
| **W-12** | **A jóváhagyási csatorna nem érhető el az ügynöknek.** A könyvtárba mentés csak javaslat; a jóváhagyás kizárólag a felület saját csatornáján át mehet, ezért egy MCP-kliens nem hagyhatja jóvá a saját javaslatát. A projekt saját kódja addig nem fut, amíg a felhasználó meg nem bízik a projektben. | Megerősíti az S1 szabályát: a Story/Agent Approval Gate-et ügynök nem kerülheti meg; felhasználói recept/könyvtár telepítés csak javaslat; az importált recept/skill karanténban marad | F4, F9 | – | – (a már elfogadott D-15 megerősítése) |

### 13.2 Nem vehető át

| Elem | Ok |
|---|---|
| Electron/TypeScript/Node futtatókör, PixiJS/WebGPU előnézet, WebCodecs | R5.1, R5.7, VISION §2.1; Node/npm/böngésző nem része a terméknek (C-18) |
| **Motifs** (kódként írt animált átfedés, Chromium CDP) | D-9, C-4, C-19; a CFA4 saját megfelelője a deklaratív recept (A réteg); ügynöki mozgásírás: H-5 (D-26) |
| Felhős beszéd- és látásszolgáltatók | VISION §2.3, D-12 (C-20) |
| Közvetlen FFmpeg-gyermekfolyamat | R5.2: csak a `cfa4-route` routeren át |
| Windows/macOS-specifikus részek (`d3d`, sharedTexture, notarizálás) | R5.1 |
| WeftCut projektformátum (`project.wcpr`, `.wcpk`) | A CFA4 projektformátuma marad; a „csomagolható, hordozható projekt” és a betűtípusok projektbe gyűjtése (ADR 0176, nem olvastam) a `docs/project-files.md` és a TITLE-CREDITS gazdájának jegye |
| Kód szó szerinti átvétele | A WeftCut MIT, így jogilag lehetne (R3.1: fejléc + nyilvántartás); ennek a stacknek nincs olyan része, amelyet Rust+Qt6 alatt át lehetne venni, ezért a terv csak elvet vesz át |

### 13.3 Felületi javaslat a Qt6-munkaterülethez (nyilvántartva: H-6)

A WeftCut **A/B Roll nézete** (A-roll főanyag, B-roll vágóképek hanggal, felirat-sor; a címek, Motifok és zene a háttérben marad) és a **Playhead panel** (mindaz, ami a lejátszófejnél játszik, átrendezhető) egyszerűsített nézet a beszélgetős videókhoz. Javaslat: javaslati jegy a Qt6-felület gazdájának (`docs/qt-parity.md`), nem része ennek a tervnek.

### 13.4 Átfedési jegyek és következmények

- **E-sorozat (`open-editors-parity`):** E1, E2, E5, E6, E15 gazdájának jegy (D-27). Az F4 az E1-re vár, az AVS-09 variánsok az E2 ágai, az MI-tesztsor az E5.
- **MEDIA-INTELLIGENCE:** W-9 jegy.
- **TITLE-CREDITS / `docs/project-files.md`:** betűtípusok projektbe gyűjtése, hordozható projekt.
- **Qt6-felület gazdája:** A/B Roll nézet és Playhead panel (13.3).
- **F0:** a WeftCut-forrást a rögzített commiton újraellenőrzi (`e1cc72b`), a nem olvasott részekkel együtt.

---

## 14. Halasztott tételek nyilvántartása (nincs elfelejtett halasztás)

**Szabály (István, 2026-12-05):** semmit nem halasztunk úgy, hogy elfelejtődjön; a tételeket most döntjük el. István 2026-12-05-én a H-1…H-17 sorok javaslatait elfogadta, a H-18-at a terv jóváhagyása zárta (ELDÖNTVE); a feladat-jellegűek (H-6…H-9, H-12…H-16) az F0/F15 átvételi feltételei. A H-18 a terv jóváhagyásával lett ELDÖNTVE, a hivatkozott C-18…C-20 és D-21…D-27 sorokkal együtt. Minden tétel, amelyet a terv „később”, „külön”, „jegy” vagy „döntés kell” szóval kezel, ebben a táblában szerepel, gazdával, feltétellel és azzal a fázissal, amely ellenőrzi. Az F0 kilépési feltétele, hogy minden sornak van gazdája és feltétele; az F15 kilépési feltétele, hogy minden sor lezárt, vagy István által indokoltan, kifejezetten jóváhagyott kivétel. Új halasztás csak sor felvételével kerülhet a tervbe. A tábla a terv része, módosítására a tervmódosítás szabálya vonatkozik (`coordination.md` §2.10).

| Kód | Tétel | Eredet | Gazda | Feltétel / mikor dől el | Ellenőrző fázis | Állapot és döntés |
|---|---|---|---|---|---|---|
| **H-1** | Valódi 3D-kamerás, exploded view, részecske, displacement receptek | C-8, D-8 | István (VISION §8) | a 3D/VFX mélységéről szóló tulajdonosi döntés; addig „nem kompatibilis” az inventoryban, receptenként azonosítóval | F0 (lista), F15 | **ELDÖNTVE** (István, 2026-12-05). Az első kiadás véglegesen 2D/2.5D; a 3D-függő receptek „3D-függő” státuszt kapnak az inventoryban. A valódi 3D külön, új terv (István indítja a VISION §8 döntése után), nem blokkolja ezt a tervet. |
| **H-2** | A Producer munkaterület külön indítható módja | D-5, VISION §2.7 | István | az F5 kilépő feltétele: döntés, hogy a Recipe Browser külön indítható-e | F5 | **ELDÖNTVE** (István, 2026-12-05). Az első kiadásban nincs külön indítható mód: egy Producer munkaterület a CFA4-n belül. Külön mód csak új tervvel. |
| **H-3** | Remotion/HyperFrames mint opcionális backend | D-9 | István | külön licenc- és runtime-jóváhagyás kérése; az F0 licencmátrixa sort tartalmaz a Remotion Company License-ről | F0 | **ELDÖNTVE** (István, 2026-12-05). Véglegesen kívül marad ettől a tervtől; csak új tervvel, külön licenc- és runtime-jóváhagyással. Az F0 licencmátrixa rögzíti a Remotion-licencet. |
| **H-4** | Központi erőforrás- és költségkeret-hatóság terve (Event Fabric Q1/E1) | D-16, S-4 | István + Event Fabric gazda | az F0-ban kiadott jegy; az F9 előfeltétele a válasz vagy az ügynök-futtató szintű keret dokumentált elfogadása | F0 (jegy), F9 | **ELDÖNTVE** (István, 2026-12-05). Az ügynök-futtató érvényesíti a kereteket e terv teljes hatályán belül; a központi hatóság külön terv, az F0-ban kiadott jegy, és nem blokkolja az F9-et. |
| **H-5** | Ügynök által írt mozgás (CFX/VfxGraph alapú, deklaratív, könyvtárba csak jóváhagyással) | D-26, C-19 | István | döntés az F12 kezdete előtt | F12 | **ELDÖNTVE** (István, 2026-12-05). Az első kiadásban nincs ügynöki mozgásírás; a recept-séma bővíthető marad. Új igény csak új tervvel. |
| **H-6** | WeftCut A/B Roll nézet és Playhead panel javaslata | 13.3 | Qt6-felület gazdája | az F0-ban kiadott jegy; a gazda döntése a `docs/qt-parity.md` szerint | F0 (jegy), F14 | **ELDÖNTVE** (István, 2026-12-05). Az F0-ban jegy a Qt6-felület gazdájának; a döntés az övé, az F14 nem függ tőle. |
| **H-7** | Snittdetektálás: egy padlóbeolvasás és tiszta redukció, hash-gyorsítótár | W-9 | MEDIA-INTELLIGENCE gazdája | az F0-ban kiadott jegy; az F11 előtt a gazda válasza | F0 (jegy), F11 | **ELDÖNTVE** (István, 2026-12-05). Az F0-ban jegy a MEDIA-INTELLIGENCE gazdájának; az F11 nem függ tőle. |
| **H-8** | Hordozható projekt és a használt betűtípusok projektbe gyűjtése | 13.2 | `docs/project-files.md` és TITLE-CREDITS gazdája | az F0-ban kiadott jegy; az F6b előtt a gazda válasza | F0 (jegy), F6b | **ELDÖNTVE** (István, 2026-12-05). Az F0-ban jegy a `project-files` és TITLE-CREDITS gazdájának; az F6b nem függ tőle. |
| **H-9** | A DATA-PG sématérkép módosítása (`story`, `agent`) | D-18 | DATA-PG gazdája | külön, kis lépés, az F9 kapuja előtt | F9 | **ELDÖNTVE** (István, 2026-12-05). A sémamódosítás kérése az F0-ban kiadva; az F9 kapuja a gazda válasza. |
| **H-10** | Felhős videógenerátor-provider engedélyezése | D-12, S-2 | István (VISION §8) | tulajdonosi döntés a felhős MI-ről; addig kikapcsolva | F11 | **ELDÖNTVE** (István, 2026-12-05). Az első kiadásban véglegesen kikapcsolva; felhős provider csak a VISION §8 döntése után, új tervvel. |
| **H-11** | A terv útja a repóba (`docs/plans/`) | D-10 | István | az F0 indítása előtt dönt módról és időről; PR addig nincs | F0 | **ELDÖNTVE** (István, 2026-12-05). A fájl itt marad a terv jóváhagyásáig; jóváhagyás után az F0 első PR-ja viszi `docs/plans/CFA4-FINAL-PLAN.md` néven. |
| **H-12** | Halasztott fizikai tesztek (AMD/Intel valódi hardver, stb.) | C-13 | a fázis felelőse | minden kihagyott teszthez sor a `docs/development/deferred-physical-tests.md`-ben (R1.15) | F15 | **ELDÖNTVE** (István, 2026-12-05). Nem döntés, feladat: minden kihagyott teszthez sor a `deferred-physical-tests.md`-ben. |
| **H-13** | StateWeaver LICENSE-ellenőrzése | S-3, D-13 | F0 | a konkrét repó LICENSE fájlja, a donor kódjának olvasása nélkül | F0 | **ELDÖNTVE** (István, 2026-12-05). Nem döntés, F0-feladat. |
| **H-14** | A WeftCut nem olvasott részei (forrás, Rust-crate-ek, nagy dokumentumok, ADR-ek) | 13. szakasz | F0 | újraellenőrzés a rögzített commiton (`e1cc72b`); eredmény a Donor Audit Reportban | F0 | **ELDÖNTVE** (István, 2026-12-05). Nem döntés, F0-feladat. |
| **H-15** | Az Event Fabric, Agent Runtime, Skill Registry, AI-réteg, `tasks`, PG-meghajtó kódszintű státusza | C-9, C-10, S-5, S-7 | F0 | capability audit; ha hiányzik, az F9 vár | F0, F9 | **ELDÖNTVE** (István, 2026-12-05). Nem döntés, F0-feladat; hiányzó függőségnél az F9 vár. |
| **H-16** | E-sorozat átfedési jegyek (E1, E2, E5, E6, E15) | D-27, O-16 | `open-editors-parity` gazdája | az F0-ban kiadott jegy; az F4 az E1-re vár | F0 (jegy), F4 | **ELDÖNTVE** (István, 2026-12-05). Nem döntés, F0-feladat: jegy kiadása; az F4 az E1-re vár. |
| **H-17** | WeftCut-küszöbértékek igazolása (cím, felirat, klip hossza stb.) | W-3, D-22 | F8, F13 felelőse | a CFA4 saját mérése vagy tulajdonosi elfogadás; addig nem kötelezők | F8, F13 | **ELDÖNTVE** (István, 2026-12-05). A küszöbök OBSERVE módban indulnak, ENFORCE csak a CFA4 saját mérése után (az F8 szabálya szerint). |
| **H-18** | A C-18, C-19, C-20 és a D-21…D-27 nyitott döntések | 3.1, 10.2 | István | eldöntésük a terv jóváhagyása előtt | a terv jóváhagyása | **ELDÖNTVE** (István, 2026-12-05, a terv jóváhagyásával). A C-18, C-19, C-20 és D-21…D-27 javaslatai (3.1, 10.2) a terv jóváhagyásával elfogadva. |
| **H-19** | Az AVS P1-donorok (OpenStoryline, HyperFrames, OpenMontage, Hypit) leltára és licenc-kapuja | F0 4. rész | István | F0 (kész): Apache-2.0 (OpenStoryline, HyperFrames), AGPL-3.0 (OpenMontage), korlátozó (Hypit) | F0, F15 | **ELDÖNTVE** (István, 2026-12-06). Kód egyik donorból sem kerül át; OpenMontage ötleteit **saját kóddal, tiszta szobában**, a Hypit ötleteit saját kóddal valósítjuk meg (a Hypit olvasható, István, 2026-12-06); a HyperFrames Apache-2.0 (a H-3 licenc-kérdése teljesült), a Studio app és a felhős render kizárva. |
| **H-20** | A leltárban nem olvasott részek | F0 4. rész | F0 | HyperFrames dokumentációs oldal és közösségi skillek, OpenStoryline `docs/` | F0 | **ELDÖNTVE** (István, 2026-12-06). Az OpenMontage kódja **tiltott olvasmány** (tiszta szoba), nem nyitott feladat; a Hypit **nem tiltott olvasmány** (István, 2026-12-06), csak a kódja nem kerül át (korlátozó licenc, R3.2); a többi nem olvasott rész F0-feladat, ha egy konkrét képesség igényli. |
| **H-21** | A G-1…G-11 hiányzó képességek átvétele fázisonként | 16. szakasz | István | a megnevezett fázis átvételi feltétele | lásd 16. szakasz | **ELDÖNTVE** (István, 2026-12-06). A javaslatok elfogadva; a G-12 (Figma/PR-/docs-to-video import, Remotion-portolás) és G-13 (felhős AI-átmenet, felhős videómodellek) kimarad. |
| **H-22** | A „Backlot” név ütközése a BacklotHub-bal | G-2 | Qt6-felület gazdája | névkonvenció a Production Workspace nézetre | F8, F14 | **ELDÖNTVE** (István, 2026-12-06). A nézet neve **Production Board**; a „Backlot” nevet nem vesszük át. |

---

## 15. Változásnapló

| Dátum | Változás | Ki hagyta jóvá |
|---|---|---|
| 2026-12-05 | A terv FINAL jóváhagyása. | István |
| 2026-12-05 | **Tervmódosítás (F0 leltár alapján), három pont:** (1) a 4. szakasz kódszintű leltár-pontosítása (Agent Runtime nincs, Event Fabric busz nincs, E1 alkalmazás nem igazolt); (2) a H-18 sorának szövegjavítása („elfogadásra várnak” → „a terv jóváhagyásával elfogadva”; az állapot ELDÖNTVE maradt); (3) az F0 átvételi feltételében a donor-számok „nem igazolt” státuszának elfogadása. Döntési sor tartalma nem változott. | István, 2026-12-05 („jóváhagyom”, a három pont kifejezett felsorolására) |
| 2026-12-06 | **Tervmódosítás (AVS P1-donorok):** új H-19…H-22 sorok (ELDÖNTVE); új 16. szakasz (G-1…G-13); fázis-kiegészítések F1, F4, F5, F6, F8, F9, F12, F13, F14, F15; F0 átvételi feltétel pontosítása; a Production Workspace nézet neve Production Board. Döntési sor tartalma nem változott. | István, 2026-12-06 („javaslataidat elfogadom … a terv módosítását jóváhagyom”) |

---

## 16. Az AVS P1-donorokból átvett képességek (ELDÖNTVE, István, 2026-12-06)

Forrás: F0 jelentés 4. rész (`/mnt/project-files/plans/F0/CFA4-FINAL-PLAN-F0-JELENTES-4-AVS-DONOROK-HIANYELEMZES.md`). Elv: **kód egyik donorból sem kerül át**; az OpenMontage (AGPL-3.0) ötleteit saját kóddal, tiszta szobában, a Hypit (korlátozó licenc, olvasható) ötleteit saját kóddal valósítjuk meg (István, 2026-12-06); felhős szolgáltatók a VISION §8 döntéséig kikapcsolva; a donor-skillek tartalma adat, nem fut (VISION §5).

| Kód | Képesség | Fázis | Állapot |
|---|---|---|---|
| G-1 | Referenciavideóból indulás: elemzés → koncepciók → költség-/időbecslés generálás előtt (saját kód; a kimenet új felvételből készül, nem a referencia másolata) | F12 | **ELDÖNTVE** |
| G-2 | Jóváhagyási kapu kontaktlappal (felvételek, prompt, költség, minőségi pont) | F4, F8, F14 | **ELDÖNTVE** |
| G-3 | Futás-visszajátszás az audit- és átmenetnaplóból | F14 | **ELDÖNTVE** |
| G-4 | Beszéd-nyers vágás javaslat (töltelékszó, akadozás, ismétlés) | F12 | **ELDÖNTVE** |
| G-5 | Szerkesztési munkafolyamat mentése újrafelhasználható sablonként | F1, F13 | **ELDÖNTVE** |
| G-6 | Gyártási típus sablonok (`PipelineTemplate`) | F9, F13 | **ELDÖNTVE** |
| G-7 | Minőségi ellenőrzések (tempó, diavetítés-kockázat, variáció, forrásmédia) OBSERVE módban | F8, F13 | **ELDÖNTVE** |
| G-8 | Determinisztikus, keresőképes render-szerződés és lint | F1–F3 | **ELDÖNTVE** |
| G-9 | Adatvezérelt diagram-/térkép-receptek, előadó-módos diasor | F6a/b/c | **ELDÖNTVE** |
| G-10 | Stílus kinyerése referenciából | F6c, F12 | **ELDÖNTVE** |
| G-11 | Recept-forrás nézet élő előnézettel | F5 | **ELDÖNTVE** |
| G-12 | Figma/PR-/docs-to-video import, Remotion-portolás | — | **ELDÖNTVE: kimarad** |
| G-13 | AI-átmenet-generálás, felhős videómodellek | — | **ELDÖNTVE: kimarad** (VISION §8) |
| Név | A Production Workspace nézet neve: **Production Board** (nem „Backlot”) | F8, F14 | **ELDÖNTVE** (H-22) |

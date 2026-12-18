# CFA4 – A PraisonAI-adaptációs terv értékelése

**Dokumentum:** CFA4-PRAISONAI-AGENT-001-ERTEKELES
**Dátum:** 2026-12-14
**Alap:** `ubuntuokos/CFA4-AI_modules` @ `fbd336ca4bdbd195f436ea48ef0b925dfeeeecae` (2026-12-13)
**Jelleg:** elemzés és javaslat. Ez a dokumentum kódot nem módosít, folyamatot nem indít.
**Célja:** eldönteni, hogy a harmadik féltől kapott *PraisonAI-adaptációs terv* bekerüljön-e a CFA4 tervei közé, és ha igen, milyen formában.

---

## 0. Vezetői összefoglaló

1. A vizsgált PraisonAI-terv **nem adaptációs terv, hanem hiánylista**. Képességeinek kb. 80 %-a a CFA4-ben már eldöntött (ADR) vagy megépített (crate) komponens.
2. A terv hasznos magja egyetlen dolog: **LLM-agent réteg** — agent-szerep, handoff, döntési hurok, emberi jóváhagyás. Ez a CFA4-ben ma nincs meg tervként.
3. Ennek a régiónak a helye a kódban **`cfa4-ai-jobs`** — ez a crate ma **még nem létezik**; a `crates/tasks/README.md` nevezi meg jövőbeli kliensként. Kapuja az **AI-F6** (`ADR-0008-ai-processing-layer.md` 570. sor).
4. A terv további részei (táblák, trait-ek, Tool Broker, modellkezelés, pénzügyi budget) **ütköznek** a meglévő döntésekkel, ezért azokat nem szabad átvenni (3.2. pont).
5. **Javaslat:** a PraisonAI-terv önálló dokumentumként ne kerüljön be. A hasznos mag egy `CFA4-AI-AGENT-001` tervjavaslat legyen (4. pont).
6. Közben **8 hiba** van a meglévő CFA4 AI-tervekben (2. pont). Ezeket a terv beillesztése előtt rendezni kell, különben a hivatkozási lánc hibás marad.

---

## 1. AI-terv leltár

A `docs/` alatt talált, a CFA4 AI-rétegére vonatkozó tervek. A státusz a fájl fejlécéből származik; a **✔** jelöltek fejlécét ebben a körben újra ellenőriztem.

### 1.1 ADR-ek (döntések)

| Fájl | Státusz | Mire mérvadó |
|---|---|---|
| `docs/adr/ADR-0008-ai-processing-layer.md` ✔ | ELFOGADVA (2026-10-30), kiadás HOLD; fejléc 4. sora elavult (H2) | Az AI-réteg fő döntése: 8 komponens, `ai.*` L4 parancsok, F0–F6 kapuk |
| `docs/adr/ADR-0018-cfa4-audit.md` ✔ | elfogadva (2026-11-08) | Közös auditnapló: `cfa4_audit` séma, `cfa4-audit` crate. **Sorszám-ütközés** (H1; 2026-12-14 óta átszámozva `ADR-0018`-ra) |
| `docs/adr/ADR-0006-backlothub-postgresql.md` | elfogadva | PostgreSQL-döntés (BacklotHub); a TASKSTORE erre épül |
| `docs/adr/ADR-0004-compute-routing.md` | elfogadva | Számítási útvonalválasztó: `crates/route`, `routing.toml`, `ai` család |
| `docs/adr/ADR-0017-context-budget.md` ✔ | elfogadva (2026-11-28) | Kimenet-költségvetés és munkanapló az MCP/asszisztens felé: `crates/automation`, új `crates/ctx` |
| `docs/adr/ADR-F8-QT6-RUST-ENGINE-2026-10-23.md` | elfogadásra vár (egui kivétel) | Az F0 kapu feltétele (H6) |

### 1.2 Tervek (`docs/plans/`)

| Fájl | Státusz | Mire mérvadó |
|---|---|---|
| `CFA4-AI-200-TERV-002.md` | D1–D13 elfogadva | A 200 képességtípus besorolása, a teljes AI-képességlista alapja |
| `CFA4-AI-UTEMTERV-2026-11-27.md` ✔ | élő állapotjelentés | Mi kész, mi vár kapura; F0 értelmezése a 74–78. sorban; OpenSet-LLM sor a 143–149. sorban |
| `CFA4-MODEL-MANAGER-001.md` ✔ | véglegesítve 1.0 (2026-11-22); indítás F0-hoz kötve (3–4. sor) | Egységes modellkezelő és -letöltő, D1–D11. **Ugyanez a fájl `docs/ai/` alatt is** (H8) |
| `docs/ai/CFA4-MODEL-MANAGER-001.md` ✔ | azonos másolat (sha256 egyezik) | lásd H8 |
| `CFA4-DATA-PG-001-1.0.md` ✔ | egyesített adatréteg-terv | Táblák, migráció, kiindulási állapot (53–68. sor) |
| `CFA4-TASKSTORE-PG-001.md` ✔ | ELFOGADVA (2026-11-07), „KÓD MÉG NINCS” (3. sor) | Feladatsor + AI-jobtár PostgreSQL-en. **`docs/ai/postgresql-adatreteg.md` néven is létezik** (H3) |
| `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001-FINAL-1.0.md` ✔ | „TERV – … nem ad engedélyt” (6. sor) | Magnitude inference-runtime átvétele (H4) |
| `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001-TELJES-VEGREHAJTASI-TERV.md` | a FINAL 1.0 végrehajtási párja | Ugyanannak a munkának a részletes lépései |
| `CFA4-MAGNITUDE-F0-*` (4 fájl) | F0-audit jelentések | Licenc, SBOM, képességmátrix, biztonsági modell |
| `CFA4-MAGNITUDE-F7-SECURITY-REPORT.md`, `CFA4-MAGNITUDE-AC-EVIDENCE-2026-12-12.md` | jelentések | Biztonsági és mérési bizonyíték |
| `CFA4-AI-MODEL-TRAINING-001.md` ✔ | JÓVÁHAGYVA 1.2 (2026-11-22); **egy függő pont: D5** (4. sor) | Helyi modellképzés, finomhangolás, TR-F0…TR-F10 kapuk (H5) |
| `CFA4-AI-MATTING-ENGINE-001-1.0.md` + `…-F0-AUDIT-LICENCKAPU-2026-12-11.md` | elfogadva + F0-audit | Mattelés-motor (MODNet/MatAnyone), licenckapu |
| CFA4-AI-ORCHESTRATION-F2-001.md + CFA4-AI-ORCHESTRATION-F2-WP0-leltar.md | fejlesztői vonal, F1 után | A DEV-AI-ORCHESTRATION-001 F2 fázisa: szabály- és SPEC-integráció (szabályjegyzék, paritásteszt, követelménygráf); fejlesztői eszköz, nem termékfunkció |
| `docs/audit/AI-ORCHESTRATION-F0-2026-10-30.md`, `…-F0-v3-2026-11-06.md`, `…-F1-felho-2026-11-06.md` | auditok | Az F0/F1 kapuk bizonyítékai |
| `docs/development/ai-orchestration/CFA4-DEV-AI-ORCHESTRATION-001-FINAL-1.0/1.2` | fejlesztői szabályok | Hogyan dolgozik a fejlesztői orchestráció (nem futásidejű agent) |
| `CFA4-AI-MODULES-HIANYLISTA-2026-12-06.md`, `…-POTLASI-TERV-2026-12-06.md`, `AI-LELTAR-2026-12-06.md`, `AI-MODULES-DONTESEK-2026-12-06.md` | munkajegyzékek | Mi hiányzik, mi dőlt el — a legfrissebb kép az AI-modulokról |
| `CFA4-AI-MODULES-ATHELYEZES-001.md` (+ `MODOSITAS-2026-12-11`) | folyamatban | A két repó közötti át helyezés (H7) |
| `CFA4-AI-NYELVI-LEFEDETTSEG-TERV-2026-12-12.md` | új terv | Nyelvi lefedettség (`docs/ai/nyelvi-lefedettseg.toml`) |
| `CFA4-AI-FOLEY-MMAUDIO-2026-10-26.md` | terv | Hang–kép szinkron mesterséges intelligencia |
| `CFA4-SUPERPOWERS-COST-001.md` | terv | Költség- és futásidő-mérés |
| `CFA4-APP-CONTEXT-MODE-001-DATA-PG-JAVASLAT.md` | javaslat | Az ADR-0017 adatréteg-kapcsolata |
| `docs/ai/postgresql-adatreteg.md`, `acs-adaptiv-eroforras.md`, `qt6-ai-felulet.md`, `modellvalasztas-091.md`, `README.md` | elfogadott háttéranyagok | Sorrend: erőforrás → adatréteg → modellválasztás → felület |

**Amit a leltár kimutat:** AI-terv van bőven (20+), de **agent-terv nincs**. A `docs/` fájllistájában nincs `agent`, `handoff` vagy `praison` nevű terv. A régió tehát valóban üres — ez a PraisonAI-terv egyetlen valódi értéke.

---

## 2. Hibajegyzék a meglévő tervekben

Minden tételnél a bizonyíték: fájl és sorszám a fenti commiton.

### H1 – Az `ADR-0008` sorszám kétszer szerepel

- `docs/adr/ADR-0008-ai-processing-layer.md` 1. sor: „CFA4 ADR 0008 – AI-feldolgozó réteg (korábban ADR 0006)”.
- `docs/adr/ADR-0018-cfa4-audit.md` 1. sor: „ADR 0008 – Közös CFA4-auditnapló (CFA4-AUDIT-001)”.
- Következmény: minden „ADR 0008” hivatkozás kétértelmű. A két ADR tartalmilag nem rokon (AI-réteg vs. auditnapló).
- **Javaslat (szerkesztés, tulajdonosi jóváhagyással):** az audit-ADR kapjon új, szabad számot (a sorrend szerint `ADR-0018`), és a fájl neve is kövesse. Utána a rá mutató hivatkozásokat (keresztlink, `docs/plans/CFA4-AUDIT-001-1.0.md` 4. sora) egy körben át kell írni.
- **Állapot (2026-12-14):** javítva a #234 A csomagjában. Az audit-ADR az `ADR-0018-cfa4-audit.md` néven él, a fejléce „ADR 0018”, és minden rá mutató hivatkozás átíródott.

### H2 – Az AI-ADR fejléce elavult

- `docs/adr/ADR-0008-ai-processing-layer.md` 4–6. sor: „**Állapot:** ELFOGADVA …; AI-crate még nincs, a közös, nem AI-s `cfa4-tasks` és `cfa4-store` (ACS-1…ACS-4) elkészült”.
- A valóság: `crates/ai-runtime-api`, `ai-service`, `ai-models`, `ai-model-registry`, `ai-llmfit`, `ai-store`, `magnitude-adapter` mind létezik.
- Következmény: a fő AI-ADR azt állítja, hogy nincs AI-crate. Ez hamis, és félrevezeti a tervezőt (a PraisonAI-terv is erre a hibára épít).
- **Javaslat (szerkesztés):** a státuszsor helyett egy „Megvalósítás állapota” blokk, crate-táblázattal, dátummal.
- **Állapot (2026-12-14):** javítva a #234 B csomagjában; a blokk a helyén van, hét crate-tel és dátummal.

### H3 – A `CFA4-TASKSTORE-PG-001` két helyen él, és a két példány eltér

- `docs/ai/postgresql-adatreteg.md` és `docs/plans/CFA4-TASKSTORE-PG-001.md`: azonos cím (1. sor), azonos hossz (232 sor), **eltérő tartalom** (sha256 más).
- A látható eltérés a hivatkozás-forma: a `docs/ai/` példány relatív linket használ (`../adr/…`, 5. sor), a `docs/plans/` példány abszolút GitHub-linket (5. sor).
- Következmény: két igazságforrás ugyanarra az ID-ra. A következő szerkesztés csak az egyikbe kerül be.
- **Javaslat (szerkesztés):** maradjon `docs/plans/CFA4-TASKSTORE-PG-001.md`; a `docs/ai/postgresql-adatreteg.md` legyen rövid mutató (cím, státusz, link). A relatív linkeket a megtartott példányban kell használni.

### H4 – A Magnitude-terv státusza nem követi a kódot

- `docs/plans/CFA4-MAGNITUDE-RUNTIME-ADOPTION-001-FINAL-1.0.md` 6. sor: „TERV – implementációra, repository-módosításra, telepítésre és konfigurálásra nem ad engedélyt”.
- Ugyanakkor létezik `crates/ai-service` és `crates/magnitude-adapter`, és a terv 130. sora maga is `cfa4-magnitude-adapter` crate-et ír le.
- Következmény: egy „nem ad engedélyt” állapotú terv mellett fut a kód. Ez pontosan az a helyzet, amiért a H6 kapu-ellentmondás kialakult.
- **Javaslat (tulajdonosi döntés):** a terv kapjon „RÉSZBEN MEGVALÓSULT” státuszt, felsorolva, mely crate-ek készültek el, és melyik fázisnál tart.

### H5 – A MODEL-TRAINING-001 nyitott D5 pontja elavult

- `docs/plans/CFA4-AI-MODEL-TRAINING-001.md` 4. sor: „Egy függő pont: a D5 hivatkozás átírása a CFA4-MEDIA-INTELLIGENCE-001 tervre, **amint az a `docs/plans`-ban van**”.
- A `docs/plans/CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md` már bent van a repóban.
- Következmény: a terv nyitott pontot jelez ott, ahol nincs.
- **Javaslat (szerkesztés):** a D5 hivatkozás átírása a mostani fájlnévre, a függő pont törlése, a státusz „JÓVÁHAGYVA 1.3”.

### H6 – Kapu-ellentmondás: F0 = „Qt6 kész”, miközben az AI-kód fut

- `docs/plans/CFA4-AI-UTEMTERV-2026-11-27.md` 78. sor: „F0 feltétele: Qt6 kész, egui eltávolítva.”
- Ugyanezen a napon a dokumentum 9. sora szerint a modellkezelő részei „még nem indultak el” az F0 miatt, a 145. sor szerint viszont az LLM-F0 audit kész.
- Eközben az `ai-service`, `magnitude-adapter`, `ai-runtime-api` crate-ek léteznek, tehát az AI-munka már elindult.
- Következmény: ugyanaz a kapu egyszerre tilt és enged. Egy új terv (mint a PraisonAI) nem tudja megmondani, mikor indulhat.
- **Javaslat (tulajdonosi döntés):** az F0 kaput bontani kell két részre: **F0-UI** (Qt6 kész, egui kint) és **F0-motor** (worker-oldali indítási engedély). Az UTEMTERV 74–78. sora ezt már sejteti („a kapu a motor/worker-részekre … vonatkozik, az UI-részekre nem”), de a szabály ott maradt egészben.

### H7 – A tervek két repóban vannak, kézi szinkronnal

- A CFA4 fő repója (`CinemaFundArchitecture4`) és a `CFA4-AI_modules` külön él; az AI-tervek egy része még a fő repóban van (`docs/plans/CFA4-AI-200-TERV-002.md` csak itt van meg).
- `docs/plans/CFA4-AI-MODULES-ATHELYEZES-001.md` és `…-MODOSITAS-2026-12-11.md` maga is ezt a mozgatást tervezi.
- Következmény: a hivatkozások egy része a másik repóra mutat (pl. `CFA4-AUDIT-001-1.0.md`), és kézzel kell szinkronban tartani.
- **Javaslat (tulajdonosi döntés):** az áthelyezési terv lezárása, utána egy „egy terv = egy hely” szabály rögzítése az ADR-0008-ban, és a maradék kereszthivatkozások egyszeri javítása.

### H8 – A `CFA4-MODEL-MANAGER-001` két azonos példányban van bent

- `docs/ai/CFA4-MODEL-MANAGER-001.md` és `docs/plans/CFA4-MODEL-MANAGER-001.md`: **byte-azonos** (sha256 `f9838d13…`), 3–4. sorban ugyanaz a státusz.
- Következmény: ugyanaz a H3-hiba, csak itt még nem indult el a szétcsúszás.
- **Javaslat (szerkesztés):** a `docs/plans/` példány maradjon; a `docs/ai/` példány törlendő vagy mutatóvá alakítandó. Ezt együtt kell csinálni a H3-mal, mert ugyanaz a minta.

**Összegzés:** H1, H2, H3, H5, H8 egyszerű szerkesztés. H4, H6, H7 tulajdonosi döntést kér. A PraisonAI-terv beillesztése előtt H1, H2 és H6 rendezendő, mert ezekre hivatkozna.

---

## 3. A PraisonAI-terv gap-analízise

### 3.1 Megfelelési tábla

| A terv része | Meglévő CFA4 megfelelő | Állapot |
|---|---|---|
| Agent-definíció, szerep, instrukció | `docs/plans/CFA4-AI-200-TERV-002.md` képességtípusok; `crates/skills` (készség-nyilvántartás, csak olvasás) | Részben. Készség van, **végrehajtható agent-szerep nincs** |
| LLM-hívás, modell betöltés | `crates/ai-runtime-api` (`InferenceRuntime::submit`, `submit_stream`, `cancel_job`), `ai-service` (`/v1/infer`, `/v1/cancel`) | **Kész** |
| Modellválasztás | `crates/ai-model-registry`, `crates/ai-llmfit`, `docs/ai/modellvalasztas-091.md`, `crates/route` (`ai` család) | **Kész** |
| Modellletöltés, licenc | `CODE`: `crates/ai-models`; `TERV`: `CFA4-MODEL-MANAGER-001` D1–D11 | **Kész terv + részben kód** |
| Eszközhívás (tool) | `crates/automation` = MCP-szerver (stdio, `rmcp`) + `crates/skills` + `crates/engine` parancsok | **Kész, más formában** |
| Erőforrás- és időkeret | `crates/tasks` ACS: `Budget`, `Manager::try_reserve`, `Monitor`, `plan`, `queue` | **Kész** |
| Kimenet-költségvetés | `ADR-0017` + `crates/automation`, tervezett `crates/ctx` | **Kész döntés, részben kód** |
| Jobállapot, lease, checkpoint-folytatás | `crates/tasks` (`queue`), `docs/plans/CFA4-TASKSTORE-PG-001.md` | **Részben** — a `checkpoint` tábla hiányzik (3.4.) |
| Auditnapló | `docs/adr/ADR-0018-cfa4-audit.md`, `crates/audit`, `cfa4_audit` séma | **Kész döntés** |
| Homokozó, jogosultság | `crates/sandbox` (Landlock + seccomp, folyamattípus-profilok) | **Kész** |
| Emberi jóváhagyás | `crates/tasks` `plan`: `NeedsApproval`; `crates/engine` `tasks.decide`; `crates/skills` `confirm: true` | **Részben** — csak feladatra, nem agent-lépésre |
| Több agent, handoff, hurok | — | **HIÁNYZIK** |
| Memória, vektoros visszakeresés | `crates/mi`, pgvector a TASKSTORE-tervben | Részben (terv szinten) |

### 3.2 Ütközések (ezeket nem szabad átvenni)

1. **§9 – tíz új tábla.** A `CFA4-DATA-PG-001-1.0.md` már eldöntötte a sémát, és a `CFA4-TASKSTORE-PG-001.md` a `tasks` sémát. Új táblacsoport csak a meglévő séma bővítéseként jöhet szóba, nem mellette.
2. **`ModelRouter` trait.** Ütközik a `crates/route` `Router`-ével (számítási útvonal) és a `crates/ai-model-registry` + `ai-llmfit` modellválasztással. Két „router” fogalom egy rendszerben zavart okoz.
3. **`AgentExecutor` trait.** Az `ai-runtime-api` már ad `InferenceRuntime`-ot `async_trait` + `CancellationToken` mintával. Új végrehajtó trait helyett ezt kell bővíteni.
4. **Új Tool Broker.** A `crates/automation` MCP-szervere és a `crates/skills` már ez a réteg. Új broker párhuzamos, versengő eszközfelületet hozna létre.
5. **„Nincs modellletöltés”.** Ellentmond a `CFA4-MODEL-MANAGER-001` D1–D11-nek és a `crates/ai-models`-nek.
6. **Pénzügyi budget és felhő-fallback.** A CFA4 AI-rétege helyi, fizetős rész nélkül (`ADR-0008` 8. pont). Felhő-fallback külön ADR-t kér, mert adatvédelmi és licenc-döntés.
7. **`chrono`.** A meglévő kód `bigint` UTC ms-t és `timestamptz`-t használ (`CFA4-DATA-PG-001-1.0.md` 61. sor). Új időkezelési könyvtár behozatala szükségtelen.

### 3.3 A valóban új rész

Egy régió marad, amit a CFA4 nem fed le:

- **agent-szerep** (személyiség, instrukció, engedélyezett eszközök, modell);
- **handoff** (egy agent átadja a feladatot a másiknak, dokumentált állapottal);
- **döntési hurok** (gondolkodás → eszközhívás → eredmény → következő lépés, korlátokkal);
- **lépés-szintű jóváhagyás** (nem csak a feladat egésze, hanem egy-egy író művelet).

Helye: **`cfa4-ai-jobs`**. Ez a crate ma nem létezik: a `crates/tasks/README.md` első bekezdése nevezi meg jövőbeli kliensként („`cfa4-ai-jobs` will be a client”). Kapuja: **AI-F6** (`ADR-0008-ai-processing-layer.md` 570. sor: „F6 – PyTorch és LLM”).

### 3.4 Kód-tények, amelyek a terv egy részét valóban értékessé teszik

A `CFA4-DATA-PG-001-1.0.md` 60. sora szerint a `tasks` sémában a kódban **csak `task`, `transition` és `outbox`** van meg. A TASKSTORE `schedule`, `checkpoint`, `estimate`, `run_history` táblái **hiányoznak**.

Ezért a terv checkpoint- és újrafelvétel-része nem ismétlés: a `crates/tasks` `queue` modulja a checkpoint-folytatás *szabályát* már tudja, de a *tárolása* nincs meg. Ez a hiány önálló munkacsomag, és az agent-hurok e nélkül nem folytatható hiba után.

---

## 4. Javaslat

1. **A PraisonAI-terv önálló dokumentumként ne kerüljön be** a `docs/plans/` alá. Neve és felépítése harmadik fél termékére utal, a tartalma pedig 80 %-ban a meglévő döntések megismétlése.
2. **A hasznos mag** kapjon saját tervjavaslatot: `CFA4-AI-AGENT-001` — „Agent-réteg a `cfa4-ai-jobs` crate-ben”.
3. Ennek a tervnek a tartalma:
   - agent-definíció és -szerep (séma + manifest);
   - handoff protokoll (állapot, felelősség, visszaadás);
   - döntési hurok, wall-time / lépés / eszközhívás korláttal (a `crates/tasks` `Budget`-jére építve);
   - lépés-szintű jóváhagyás a `crates/engine` `tasks.decide` mintájára;
   - eszközök az `crates/automation` MCP-n és a `crates/skills` nyilvántartáson át, **új broker nélkül**;
   - audit minden lépésre a `cfa4_audit` sémába.
4. A terv **előfeltétele** a H1, H2, H6 rendezése, valamint a `checkpoint` / `run_history` táblák pótlása (3.4.).
5. A `cfa4-ai-jobs` crate létrehozása külön döntés; addig a terv az `ai-runtime-api` és a `tasks` közötti réteget írja le, crate-név nélkül.

---

## 5. Ellenőrzés és nyitott pontok

**Ellenőrizve ebben a körben** (fájl + sor a fenti commiton):

- `ADR-0008-ai-processing-layer.md` 1, 4–6, 553. sor;
- `ADR-0018-cfa4-audit.md` 1, 4–5. sor;
- `ADR-0017-context-budget.md` 1–4. sor;
- `CFA4-TASKSTORE-PG-001.md` és `docs/ai/postgresql-adatreteg.md` 1–8. sor, 232 sor, eltérő sha256;
- `CFA4-MODEL-MANAGER-001.md` két példánya, azonos sha256 `f9838d13…`;
- `CFA4-DATA-PG-001-1.0.md` 53–68. sor;
- `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001-FINAL-1.0.md` 1–12, 130. sor;
- `CFA4-AI-MODEL-TRAINING-001.md` 1–8. sor;
- `CFA4-AI-UTEMTERV-2026-11-27.md` 6–11, 74–91, 115, 143–149. sor;
- crate-lista: `ai-runtime-api`, `ai-service`, `ai-models`, `ai-model-registry`, `ai-llmfit`, `ai-store`, `magnitude-adapter`, `tasks`, `store`, `sandbox`, `route`, `skills`, `automation`, `audit` — mind létezik; **`ai-jobs` nem**;
- `crates/ai-runtime-api/src/traits.rs` 14, 23, 36. sor (három trait);
- `crates/skills/README.md`, `crates/route/README.md`, `crates/automation/src/lib.rs` 1–8. sor, `crates/tasks/README.md` 1–8. sor.

**Nem ellenőrizve:**

- A teljes `docs/` szövegének átfésülése „handoff” / „agent” szóra (a fájllista alapján nincs ilyen terv, de teljes szövegkeresés nem futott le).
- A `CinemaFundArchitecture4` repó (privát, API 404) — a H7 állítás csak a helyi, elavult klónra és a jelen repó hivatkozásaira épül.
- A PraisonAI-terv eredeti szövege nincs a repóban; a 3. pont a kapott példány tartalmára épül.

**Ez a dokumentum nem módosít kódot, nem hoz létre branchet, nem commitol és nem pushol.**

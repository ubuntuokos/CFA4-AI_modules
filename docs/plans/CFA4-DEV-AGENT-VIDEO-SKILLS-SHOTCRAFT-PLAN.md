# CFA4-DEV-AGENT-VIDEO-SKILLS-SHOTCRAFT-PLAN – egységes megvalósítási terv

> **Állapot:** **VÉGLEGES (FINAL), JÓVÁHAGYVA – István, 2026-12-07.** A C-1…C-17 és D-1…D-10 döntések ELDÖNTVE. **Az implementáció (F0 is) külön „F0 mehet” utasításra indul** (R1.1, R1.2a); PR, ág vagy issue addig nincs. A terv repóba vitele (D-10) István külön utasítására történik.
> **Dátum:** 2026-12-04 · **Nyelv:** magyar · **Szerző:** Claude (projekt-szál)
> **Egyesíti:** `CFA4-DEV-AWESOME-AGENT-VIDEO-SKILLS-001` FINAL 1.0, `CFA4-DEV-VIDEO-SHOTCRAFT-001` FINAL 1.0, és
> `CFA4-DEV-MOTION-VIDEO-SKILL-001` FINAL 1.0 (ez utóbbi ugyanabban a chatüzenetben érkezett, ezért bevettem; ha nem
> kellene, a 7. fázis és a 3. szakasz érintett sorai törölhetők).
> **Elolvasott repóanyag:** `VISION.md`, `AGENTS.md`, `CLAUDE.md`, `docs/coordination.md`, `docs/rules/*`, valamint a
> kapcsolódó tervek (VFX-001, TITLE-CREDITS-001 1.1, MEDIA-INTELLIGENCE-001 2.0, DATA-PG-001, EVENT-FABRIC-001,
> AI-ORCHESTRATION-F2-001, SKILLEVALUATOR D1, ADR-0006). Amit nem tudtam ellenőrizni, azt „nem ellenőrzött”-nek jelölöm.
> **A terv nem ad implementációs engedélyt** (`AGENTS.md` R1.1, R1.2a; `coordination.md` §2.10). Jóváhagyás csak a
> kifejezett „jóváhagyva” vagy „mehet”.

---

## 1. Rövid összefoglaló (ezt érdemes elolvasni)

A három specifikáció egy rendszer három rétege, és így egyesítettem őket:

| Réteg | Mi ez | AI kell hozzá? | Forrás |
|---|---|---|---|
| **A. Shot Recipe & Motion Design Engine** | Deklaratív mozgás-, shot-, átmenet-, tipográfia- és stílusrecept-katalógus, előnézet, alkalmazás az idővonalra | Nem | ShotCraft |
| **B. Production Workflow & Gate Engine** | Produkció szakaszokra (REF → STORY → CHARACTER → KEYFRAMES → CLIPS → AUDIO → EDIT/FINAL), kapuk, BLOCK→FIX→RECHECK, emberi review | Nem (a mérések nem AI-k) | Motion Video Skill |
| **C. Agent Video Skills Layer** | Tervező-, szerkesztő-, QA-, variáns-, B-roll- és kompozíciós ügynök-képességek, a recept- és workflow-motorra ültetve | Igen, opcionális | Agent Video Skills |

**Építési sorrend:** A → B → C. Az A és a B AI nélkül teljes értékű, és a C csak ezek fölé kerülhet. Az AI nem renderel és
nem szerkeszt közvetlenül: Recipe Plan-t vagy `AgentEditTransaction`-t állít elő, amelyet a felhasználó előnézet után hagy jóvá.

**Három ütközés, amelyről a jóváhagyás előtt dönteni kell** (részletek a 3. szakaszban):

1. **A donor skill kódját a CFA4 nem futtatja** (`VISION.md` §5), az AVS-spec viszont „Live Agent Evaluation”, „Sandbox Execution”
   lépést ír elő a donor skillekre. A javaslat: a donor tartalma adat; a képességet CFA4-natív, deklaratív recept- vagy
   prompt-sablon formában vesszük át, és a „futtatásos” értékelés a fejlesztői eszközláncban (`cfa4_devtools`) történik, a termékben nem.
2. **PostgreSQL:** az ADR-0006 szerint a PG a BacklotHub adattára, a motor és a `crates/*` nem használ adatbázist, és a BacklotHub csak
   szerkesztőfolyamaton kívül élhet (R5.4a). A receptregiszternek tehát nem lehet PG-függése a médiaútban. Javaslat: fájl- és projektalapú tárolás, a PG csak opcionális tükör.
3. **Az MI alsó határa** (12 GB GPU, nincs önálló GPU nélküli AI-út, `VISION.md` §5) ütközik a specek „CPU-only fallback” elvével,
   amennyiben az az AI-ügynökökre vonatkozna. Javaslat: a CPU-only elv az A és B rétegre és a mérésekre vonatkozik, az AI-ra nem.

---

## 2. Bemenetek és hatókör

### 2.1 Mi kerül be (csak a hiányzó képesség)

- Receptmotor: kamera-, shot-, átmenet-, tipográfiai-, termék- és réteg-recept; stíluskönyvtár; user recept; recept→idővonal leképezés; recept-előnézet.
- Gate-motor: produkciós állapotgép, artefaktum-revízió és hash, QA-riport, emberi review, beat grid, kontinuitás-flag.
- Ügynök-réteg: produkciós tervező (AVS-01), workflow-motor (AVS-02), szerkesztő ügynök (AVS-03), shot/jelenet (AVS-04), ritmus és narratíva (AVS-05),
  motion-tervezés és validáció (AVS-06/07), script→videó (AVS-08), variánsok (AVS-09), B-roll (AVS-10), editorial QA (AVS-11), képesség-kompozíció (AVS-12).

### 2.2 Mi nem kerül be (kizárások, mindhárom spec szerint és a repó szabályai szerint)

Külön alkalmazás, külön timeline, külön render/codec/modell-/cache-/TTS/STT/Media-Intelligence-rendszer, Node/npm/Remotion/React/böngészőfuttatókör a termékben,
automatikus donor-telepítés, automatikus modell- vagy donor-letöltés, ellenőrizetlen projektmódosítás, flattenelt animáció, Windows/macOS/ARM, kötelező felhő.

---

## 3. Ütközések és eltérések a repó dokumentumaival

**Döntés (István, 2026-12-07):** a C-1…C-17 sorok javaslatait elfogadta, ezek **ELDÖNTVE**: a „Javaslat” oszlop tartalma rögzített döntés (a D-1…D-4 hivatkozások a 9. szakasz döntéseire mutatnak). A terv egészének jóváhagyása és az implementáció indítása külön „jóváhagyva”/„mehet” üzenetre vár (R1.2a).

Jelölés: **K** = kötelező szabály ellenében (dönteni kell), **E** = eltérés/pontosítás, **I** = információ.

| # | Típus | A specifikáció állítása | A repó mit mond | Döntés (ELDÖNTVE, a javaslat szerint) |
|---|---|---|---|---|
| C-1 | **K** | Donor skillek „Live Agent Evaluation”, „Harness Check”, „Sandbox Execution (AVT-008)”: a skill lefut | `VISION.md` §5: „a skill kódját a CFA4 nem futtatja”, „a vizsgált skill tartalma adat, nem utasítás”; az import nem aktiválás | A termék csak adatot tölt be (deklaratív recept, sablon, metaadat). A futtatásos Tier 3 és a harness a `cfa4_devtools/skillqa` fejlesztői láncban marad; a terméknek a kész, vizsgált adat kerül. **Döntés: D-1.** |
| C-2 | **K** | Recept- és workflow-adatok PostgreSQL-ben | ADR-0006: PG = BacklotHub; nincs DB-crate a motorban; R5.4a: BacklotHub csak szerkesztőfolyamaton kívül | A recept- és produkciós metaadat projektfájlban (`.fcproj`) és a felhasználói könyvtárban él, verziózott JSON/TOML sémával. PG-tükör csak opcionális, a BacklotHub/DATA-PG terv keretében. **Döntés: D-2.** |
| C-3 | **K** | „CPU-only fallback” az ügynök-munkafolyamatra is | `VISION.md` §5: AI alsó határa 12 GB GPU + 16 GB RAM, önálló GPU nélküli AI-út nincs (2026-11-07) | CPU-only az A/B rétegre (recept, előnézet, mérés, QA, gate). Az AI-lépések a határ alatt „nem támogatott”, a többi fut. **Döntés: D-3.** |
| C-4 | **K** | ThinkRail és „Claude Code CLI orchestration” a meglévő komponensek között | `CFA4-AI-ORCHESTRATION-F2-001` §1: a ThinkRail és a Pi + Claude **szünetel** (D-C2); a Claude Code a fejlesztői útvonal. `VISION.md` §2.3: az MI helyi, a felhős csak kifejezett engedéllyel (§8 nyitott) | Sem a ThinkRail, sem a Claude Code nem termékfüggőség. Az ügynök-réteg a CFA4 helyi MI-rétegére (`CFA4-AI_modules`, ADR-0008) épül. |
| C-5 | **K** | Szabály: „Idő: start frame / end frame / FPS” a recept paraméterei között | R5.10: minden idő `cfa4_time::Tick`; frame csak megjelenítés | A séma időt Tickben tárol; a frame/FPS csak UI-konverzió. |
| C-6 | **K** | A tervet fejlesztői átadásra kész specifikációként kezeli, a Motion Preview, Timeline Adapter stb. mind „CFA4-native, új” | `CFA4-VFX-001` (jóváhagyva 2026-11-22): a VFX „tartalmi réteg a meglévő render-infrastruktúrán”, nincs második motor/kiértékelő/formátum; X-7: Lottie egyetlen gazdája a TITLE-CREDITS | A „Motion Primitive Layer” **nem új motor**: a meglévő kulcskocka-/VfxGraph-adatmodellre leképező réteg, csak a lefedetlen hiányt pótolja (VFX-001 §3, X-1). Átfedés jelzése: R1.4, `coordination.md` §2.8. **Döntés: D-4.** |
| C-7 | **K** | Tipográfiai animáció „bővíti a Title/Credit/Animated Typography rendszert” | `CFA4-TITLE-CREDITS-001` 1.1 (C16–C24 fázisok) a gazda | A tipográfiai receptek a TITLE-CREDITS kliensei, és csak a megfelelő C-fázis után ütemezhetők. |
| C-8 | **E** | 3D kamera, orbit, exploded view, mélység, részecske, displacement receptek | `VISION.md` §8: a 3D/VFX mélysége nyitott tulajdonosi döntés; VFX-001: VFX-8 felfüggesztve; VFX-2…6 a render-terv függőségeire vár | Első kiadásban 2D/2.5D receptek (pan, tilt, dolly-szerű skálázás, parallax, rétegmélység). A valódi 3D-kamerát igénylők „nem kompatibilis / később” státuszt kapnak az inventoryban. |
| C-9 | **E** | A SkillEvaluator/SkillSpector teljes pipeline (Tier 1–3, harness, sandbox) „meglévő” | Én a repóban a D1 intake+parser csomagot (`python/cfa4_devtools/skillqa`, jóváhagyva 2026-11-29), a SkillSpector 2.13.7 lockfájlt és a D0-jelentést találtam; a többi szint állapotát nem ellenőriztem | F0-ban leltár: mi kész (D1), mi terv. A C réteg befogadási fázisa csak a kész szintekre építhet. |
| C-10 | **E** | Skill Registry, Agent Runtime, Model Manager, Tool Manager, Event Fabric „meglévő” | Terv/ADR szinten léteznek (AI-ORCHESTRATION-F2, EVENT-FABRIC-001 jóváhagyva, ADAPTIVE-CAPABILITY-001); futó kódállapotukat nem ellenőriztem | F0 capability audit minden függőségre: kód / terv / nincs. Ahol nincs, az az ügynök-fázis előfeltétele, nem ennek a tervnek a feladata. |
| C-11 | **E** | „Asset” = 149 SFX, receptek, thumbnailek, minták | R4.2: minden assethez `.attribution` kísérőfájl és `ATTRIBUTION.md`-sor (`cargo xtask assets`); R4.3: bizonytalan licenc nem kerül be; R6.4: nagy bináris nem a repóba, rögzített commit + sha256 | A recept-adat (szöveg) és az asset (SFX, kép) külön licenckezelés. SFX csak licenc-audit után, letöltve, nem commitolva. |
| C-12 | **E** | „az upstream nem módosítható”, donor-neveken alapuló hivatkozások | R3.5 / `test_independence.py`: az upstream márkanevei nem kerülhetnek vissza a repóba | A repóba kerülő változatban „upstream”, a donorok neve csak a donor-nyilvántartásban és az attribúcióban; ezt ellenőrizni kell a `test_independence.py`-vel. |
| C-13 | **E** | DoD: „NVIDIA tesztelt, AMD/Intel vizsgálva”, „CPU fallback tesztelt” | R0.4: a gép adatai a `reference-machine.md`-ből, a tulajdonost nem kérdezzük; R1.15: kihagyott fizikai tesztről sor a `deferred-physical-tests.md`-be; R5.3: NVIDIA-út csak gyártófüggetlen pár mellett | A kapuk a referenciagépre és CPU-ra mérnek; az AMD/Intel valódi hardveres próba halasztható, a sorral. |
| C-14 | **E** | Új „Agent Video Workspace”, „Motion Browser”, „Production Workspace” | R5.7: minden új felület a Qt6-ba (`python/cfa4_qt/`); egui csak hibajavítás; VISION §2.7: részterület külön indítható is lehet | Mindhárom egyetlen, közös „Producer” munkaterület panelkészlete; nem külön alkalmazás. |
| C-15 | **I** | Új AI-modellek, donor-modellek | VISION §5: modell csak licenc- és forrásrögzítéssel, felhasználói tudtával töltődik le | Nincs változás; a terv új modellt nem vesz fel. |
| C-16 | **I** | 12+ donor (P1–P3) egy tervben | R1.6 (egy PR = egy téma), R1.11 (30-nál kevesebb nyitott PR), R1.3 (csak a saját projekt) | Donoronként és fázisonként külön PR és külön jóváhagyás. A donorok kiválasztása a F0 inventory után. |
| C-17 | **I** | A terv helye | R1.14 és `coordination.md` §2.11: a terv a `docs/plans/`-ba kerül, PR-ral; VISION §2.6: a terv a `main`-en él. István utasítása (és a projekt beállítása): tervet **soha** nem PR-ben, hanem Markdown-fájlban, jóváhagyásra küldünk | A fájl itt marad jóváhagyásig. A repóba vitelről (útvonal, mikor, ki) István dönt, PR nem készül addig. **Döntés: D-10.** |

---

## 4. A meglévő képességek elhatárolása (ne építsük újra)

A leltár a repó terveiből készült; az „állapot” oszlopot az F0 kódszintű auditja erősíti meg.

| Terület | Meglévő/jóváhagyott terv | Hogyan kapcsolódik |
|---|---|---|
| Effektek, motion graphics tartalom | `CFA4-VFX-001` (VfxGraph, G-xx katalógus) | A recept-leképezés célja; csak a hiányt pótoljuk (repeater, trim path stb. a gazdaprojekteknek átadva) |
| Címek, stáblista, animált tipográfia, Lottie | `CFA4-TITLE-CREDITS-001` 1.1, `docs/credits-plan.md` | A tipográfiai és átmenet-szövegrecept ennek klienseként |
| Média-keresés, jelenet- és objektumadat | `CFA4-MEDIA-INTELLIGENCE-001` 2.0 | AVS-04/10 elsődleges adatforrása; recept-természetesnyelvű keresés később, opcionálisan |
| Skill-befogadás, biztonsági vizsgálat | SKILLEVALUATOR D1 (kész), SkillSpector lock, `docs/development/skillspector.md` | A donor-skill intake kizárólag ezen át; megkerülni tilos |
| Eseménybusz | `CFA4-EVENT-FABRIC-001` 1.0 + illesztési melléklet | A `VIDEO_AGENT_*` események ennek sémájába kerülnek |
| Adatréteg | `CFA4-DATA-PG-001` 1.0, ADR-0006 | C-2 szerint |
| MI-réteg, modellek | `CFA4-AI_modules` ADR-0008, ADAPTIVE-CAPABILITY-001 | Modellválasztás, erőforrás-becslés itt, nem új Model Manager |
| Felirat, beszéd, hang | Subtitle Studio terv, Voice Studio, Kokoro, Whisper | AVS-08 és audio-gate kötelezően ezeket használja |
| Élő stúdió | `CFA4-LIVE-STUDIO-001` | Nem érintett |
| Vezérlőfelület, parancsok | `crates/engine` (minden parancs), `cfa4-cli serve`, MCP | Minden új képesség parancs (id, címke, paraméter, enabled, run) |

---

## 5. Egységes architektúra

### 5.1 Elvek (a három specből közös, a repó szabályaihoz igazítva)

1. **Minden parancs** a `crates/engine`-ben; a Qt6-felület és az ügynök ugyanazt a parancsot hívja (CLAUDE.md „Everything is a command”).
2. **Deklaratív adat, nem kód.** A recept mozgásleírás, nem futtatható szkript. A parser ellenséges bemenetet kap: korlátos méret, mélység, számok; `Result`, nincs `unwrap`/`panic` (R2.1–R2.4); mutációs fuzz.
3. **Nem destruktív.** A forrásmédia és az eredeti szerkesztés érintetlen; minden módosítás tranzakció: validálás → előnézet → diff → engedély → commit → visszavonás. Egy visszavonási lépés.
4. **Szerkeszthető eredmény.** A recept kulcskockákat, réteget, kamerát, szöveget, maszkot, átmenetet hoz létre, nem flattenelt videót.
5. **Auditálható.** Minden ügynöki művelet naplózva (`cfa4_audit`, ADR-0008), Event Fabric-eseménnyel.
6. **Adaptív, nem tiltó.** A recept és az előnézet gyengébb gépen is elérhető (draft/proxy/queue/ütemezés); a becsült idő látszik. Az AI-lépések a VISION §5 határa alatt „nem támogatott”.
7. **Fail-closed.** Ellenőrizetlen skill vagy recept nem aktiválódik a projektben.

### 5.2 Modulhatárok (logikai; a fájlrendszeri elhelyezés a meglévő crate-struktúrához igazodik, F0-ban döntjük el)

- **Rust, UI-független** (a layering szabályai: L5 alatt nincs egui/winit): `recipe-schema`, `recipe-registry` (import, verzió, duplikátum, licenc/provenance), `recipe-parser`, `recipe-validator`, `motion-mapping` (recept → meglévő kulcskocka/VfxGraph), `style-engine`, `recipe-preview-adapter`, `recipe-timeline-adapter`, `production-gate` (állapotgép, GateRun, HumanReview), `agent-edit-transaction`.
- **Qt6/PySide6** (`python/cfa4_qt/panels/`): Recipe Browser, Inspector, Preview, Transition/Typography/Style Browser, Apply dialog, Licence panel, User Recipe Editor, Production Workspace (Stage Navigator, Gate Detail, Artifact Panel), Agent Video Workspace (Plan, Storyboard, Variant Compare, Editorial QA, Activity, Resource Status). A Qt csak a `cfa4-cli serve` felületen át éri el a motort.
- **Ügynök-réteg** (helyi MI, a CFA4-AI_modules ADR-0008 szerint): capability-regiszter (a Skill Registry kiterjesztése, nem új tár), Planner, Editorial agents, Composition.

### 5.3 Egységes adatmodell (a három spec objektumai összevonva)

| Objektum | Forrás | Megjegyzés |
|---|---|---|
| `Recipe`, `RecipeVersion`, `RecipeParameter`, `RecipeCategory` | ShotCraft §5 | Kötelező mezők a spec szerint; idő Tickben |
| `Style` (+ profil: szín, tipográfia, mozgás, átmenet, kamera, effekt, easing) | ShotCraft §8 | Külön katalógus, nem keveredik a recepttel; ütközésfeloldás: felhasználó > explicit recept > stílus > CFA4-alap |
| `UserRecipe` | ShotCraft §17 | Elkülönül a donor receptektől; export/import verziózott, validált |
| `LicenseRecord`, `Provenance` | ShotCraft §18, AVS §14 | Recept-metaadat és asset licence külön sor; License Gate |
| `RecipePlan` | ShotCraft §15 | AI kimenet; csak javaslat |
| `MotionProduction`, `ProductionStage`, `ProductionArtifact`, `GateRun`, `HumanReview`, `ScenePlan`, `KeyframeSet`, `ClipRecord`, `AudioTrackPlan`, `CharacterProfile`, `ReferenceAnalysis`, `EditSequenceLink` | Motion Video Skill §10 | A CFA4 idővonala az egyetlen igazságforrás; az `EditSequenceLink` csak hivatkozás |
| `AgentVideoTask`, `EditorialPlan`, `AgentEditTransaction`, `VideoQAReport` | AVS §16 | A tranzakció ugyanazt a mechanizmust használja, mint a recept-alkalmazás |
| `AgentCapability` (a Skill Registry bejegyzése, típusokkal: `SHOT_RECIPE`, `MOTION_RECIPE`, `STYLE_RECIPE`, `VIDEO_WORKFLOW` …) | AVS §7–8 | Verzió, forrás, licenc, hash, kompatibilitás, validációs eredmény, hardverigény |

**Tárolás:** projektfájl + felhasználói könyvtár (verziózott séma, migrációs teszt, régi projektek kompatibilitása); nagy médiát és előnézetet a meglévő asset/cache rendszer kezel (új cache-infrastruktúra nincs). Az előnézeti cache kulcsa: recept ID + verzió + paraméter-hash + stílus ID/verzió + forrásmédia-hash + felbontás + képkocka-tartomány + effektkonfiguráció; az érvénytelenítés determinisztikus.

---

## 6. Fázisok és függőségek

Minden fázis külön jóváhagyás után indul, külön PR(ok)-ban, és az átvételi feltételek teljesülése nélkül nem „kész” (VISION §2.5: bizonyíték, nem állítás; „nem igazolható teszt nem PASS”).

```
F0 ─► F1 ─► F2 ─► F3 ─► F4 ─► F5 ─┬─► F6a (átmenet)
                                   ├─► F6b (tipográfia)  [TITLE-CREDITS C-fázis után]
                                   ├─► F6c (stílus)
                                   └─► F7  (SFX)         [licenc-audit után]
                 F4 ─► F8 (gate-motor + Production Workspace)
         F4 + F8 + (SkillEvaluator kész szintek, MI-réteg) ─► F9 ─► F10 ─► F11
                                                               F12 (kapu) minden után
```

### F0 – Capability audit, donor-inventory, licenc (csak dokumentum és audit, termékkód nélkül)
- **Feladat:** (a) kódszintű leltár a 4. szakasz minden függőségéről (kód / terv / nincs), (b) donor-inventory: ShotCraft (152 recept, 209 stílus, SFX 149/16 — a számok ellenőrzése), Motion Video Skill, AVS P1-donorok (OpenStoryline, HyperFrames, OpenMontage, Hypit, motion-skills), (c) licencmátrix recept/asset/SFX/betűtípus szerint, (d) átfedési jelentés a VFX-001, TITLE-CREDITS, MEDIA-INTELLIGENCE, SKILLEVALUATOR projektgazdáknak (R1.4), (e) a javasolt helyek a crate-struktúrában.
- **Kimenet:** Donor Audit Report, Recipe/Style/Transition/Typography/SFX Inventory, License Matrix, Capability Gap Matrix, Compatibility Report.
- **Átvétel:** minden donor-elem nyilvántartott (ID, útvonal, paraméter, licenc, import- és CFA4-megfeleltetési státusz); ismeretlen licencű elemek kizárva; duplikátumok és demo-only elemek jelölve; a 152/209 szám igazolva vagy cáfolva.
- **Donor-futtatás:** csak fejlesztői auditkörnyezetben, nem a termékben; a donor kód nem fut a CFA4 folyamatában.

### F1 – Recept-séma, registry, parser, validator (Rust, UI nélkül)
- Deklaratív séma (`recipe_id`, kategória, paraméterek, fázisok, kulcskockák, easing, időtartam, kompatibilitás, licenc, provenance), verziózás, keresőindex, duplikátum-felismerés.
- Parser/validator hibaosztályokkal; méret- és mélységkorlát; path-traversal és symlink védelem importnál; archívumkibontás-ellenőrzés.
- **Átvétel:** érvényes recept importálható, hibás elutasítva, verzió megmarad, duplikátum azonosítható, a motor UI nélkül fut; fuzz-teszt a parserre; hiba nem sérti a registryt.

### F2 – Motion primitívek leképezése (a meglévő rendszerre)
- Pozíció, skála, forgatás, opacitás, horgony, útvonal (vonal, Bézier, többpontos, zárt), maszk, réteg, mélység (2.5D), easing (lineáris, ease, köbös Bézier, spline, lépcső, bounce, elastic, back, egyedi), motion blur, szövegmozgás.
- Csak a hiányzó primitív készül el; a többi a meglévő kulcskocka-/VfxGraph-rendszerre képez (C-6).
- **Átvétel:** a primitívek CFA4-natív formában leírhatók; a mapping dokumentált; a donor futtatókörnyezetére semmi nem támaszkodik; golden-képes teszt az easing és az útvonal pontosságára (küszöb a mért baseline-ból, VFX-001 szerint).

### F3 – Előnézet és cache
- Draft/Standard/HQ/Frame előnézet; play, loop, léptetés, A/B, eredeti/recept összevetés; adaptív minőség (CPU/GPU/VRAM/RAM/képkockaidő mérés); becsült idő jelzése.
- **Átvétel:** a funkció gyenge GPU-n és CPU-n is elérhető (draft); cache-érvénytelenítés determinisztikus tesztekkel; előnézeti hiba nem dönti le a motort (R2.5: `catch_unwind` a háttérmunkán).

### F4 – Idővonal-adapter és tranzakciók
- Alkalmazás: kijelölt klip/réteg/cím/alakzat/kép/több klip; módok: csere, hozzáfűzés, keverés, új réteg, beágyazott csoport; az inkompatibilis mód nem választható; meglévő kulcskockát engedély nélkül nem töröl; ütközést jelez; Revert, Duplicate, „Mentés user receptként”.
- Közös **tranzakciós mechanizmus** (validálás → előnézet → diff → engedély → commit → rollback), amelyet a későbbi `AgentEditTransaction` is használ.
- **Átvétel:** natív, szerkeszthető objektumok jönnek létre; undo/redo; projektmentés és újratöltés; a forrásmédia változatlan (hash-teszt); destruktív művelet explicit jóváhagyással.

### F5 – Qt6 Recipe Browser
- Kereső (név, leírás, kategória, címke, mozgástípus, használati cél), szűrők, kedvencek, utoljára használt, user/donor recept, licencállapot; előnézeti panel; paraméter-inspektor, amely csak a recept által támogatott paramétereket mutatja; Apply vezérlők.
- **Átvétel:** keresés, előnézet, paraméterezés, alkalmazás a felületről; i18n a `i18n/*.tsv`-ben (R5.8); UI-hiba nem okozhat motorösszeomlást; automation id minden widgetnek; `--smoke --screenshot` ellenőrzés.

### F6a/b/c – Átmenet, tipográfia, stílus (külön jóváhagyás mindhárom)
- **F6a Átmenet:** két klip közé, előnézettel, natív átmenet-objektumként; 15 típus a spec szerint, a ténylegesen megvalósíthatók az inventory alapján.
- **F6b Tipográfia:** a TITLE-CREDITS C-fázisai után; a szöveg végig szerkeszthető; betűtípus: nincs új betűfájl a repóban (R4.5), `CFA4_FONTS_DIR`.
- **F6c Stílus:** 209 stílus-inventory alapján; részleges alkalmazás, visszaállítás, recept+stílus kombináció, dokumentált és visszafordítható prioritás.

### F7 – SFX integráció
- Csak licenc-audit után (R4.2, R4.3); a meglévő Audio Tools / Sound Library használata; recept→SFX ajánlás opcionális; provenance megőrzése.
- **Átvétel:** csak licencelt hang érhető el; az idővonalra natív audioobjektumként kerül; a hangok nincsenek commitolva (R6.4: rögzített commit + sha256, letöltés a felhasználó tudtával).

### F8 – Production Workflow & Gate Engine (Motion Video Skill)
- Állapotgép: NOT_STARTED, READY, RUNNING, PASS, PASS_WITH_WARNINGS, BLOCKED, REVIEW_PENDING, REVIEW_PASS, REVIEW_FAIL, NOT_APPLICABLE (csak indoklással); BLOCK→FIX→RECHECK, a régi QA-eredmény megmarad; artefaktum-módosítás érvényteleníti a kapcsolódó kaput (revízió + hash).
- Hét szakasz: REF (mérhető referenciaelemzés, mérésenként típus, érték, mértékegység, tartomány, bizonytalanság, módszer/verzió, hash), STORY, CHARACTER (karakter nélküli produkcióban N/A), KEYFRAMES, CLIPS, AUDIO, EDIT/FINAL.
- Beat grid produkciós metaadat, nem külön idővonal; a BPM-hez kötött automatikus vágás csak opt-in.
- QA: a gépi mérés PASS/WARN/BLOCK, a szubjektív kérdés mindig REVIEW; FINAL emberi review nélkül nem lehet teljes PASS; az új szabályok először OBSERVE módban futnak, mért tesztanyag után válnak ENFORCE-szá.
- Provider nélkül is lefut: terv, prompt-csomag, QA-vázlat; a hiányzó média `WAITING_FOR_MEDIA`, nem hamis PASS.
- Külső generátor felé feltöltés előtt a felhasználó látja, mi megy ki (VISION §2.3).
- **Átvétel:** a spec AC-01…AC-22 (Motion Video Skill) megfelelője, különös tekintettel AC-14, AC-19, AC-22.

### F9 – Ügynök-alapok: capability-regiszter, szerkesztői adapter, események
- A Skill Registry kiterjesztése capability-típusokkal és mezőkkel (verzió, forrás, licenc, hash, hardverigény, evaluator- és dedup-eredmény); donor-intake csak a kész SkillEvaluator-szinteken át; végállapotok: ACCEPTED, ACCEPTED WITH RESTRICTIONS, DUPLICATE, REJECTED, QUARANTINED, NEEDS REVIEW.
- Agent–Editor Operation Adapter: az F4 tranzakciós mechanizmusán; műveletek: elem létrehozás, pozícionálás, trim, split, átmenet, cím, felirat, audio, sáv, marker, szekvencia, ág.
- `VIDEO_AGENT_*` események (task ID, project ID, időbélyeg, capability ID, kontextus).
- Jogosultságok: fájl, hálózat, folyamat, hitelesítő adatok, projekt, eszköz; időkorlát, erőforráskorlát, fail-closed.
- **Előfeltétel:** AI-réteg és modellkezelés kód szinten (C-10). Ha nincs, az F9 vár.

### F10 – Szerkesztői intelligencia
- AVS-01 (tervező), AVS-04 (jelenet/shot), AVS-05 (ritmus, narratíva), AVS-08 (script→videó, a meglévő Voice Studio/Audio Tools/felirat használatával), AVS-10 (B-roll; a Media Intelligence az elsődleges találati forrás).
- AVS-06/07 és ShotCraft AI Shot Planner: a `RecipePlan` csak a Recipe Engine-t használja, előnézetet ad, az Apply a felhasználó dolga.
- **Átvétel:** brief → plan → scene → shot → recipe → előnézet → jóváhagyás → idővonal; AI nélkül az A/B réteg teljes.

### F11 – Szerkesztő ügynök, variánsok, QA, kompozíció
- AVS-03 (vágási javaslatok, igazítás beszédhez, redundancia), AVS-09 (variánsok ágként, összehasonlítás, az eredeti idővonal megőrzése), AVS-11 (editorial QA riport; javítás csak engedéllyel), AVS-12 (kompatibilitás, függőségek, redundáns skillek párhuzamos futásának tiltása).
- **Átvétel:** AVS AC-11…AC-13, AC-20; az ügynök a felhasználói projektet jóváhagyás nélkül soha nem módosítja.

### F12 – Minőség-, teljesítmény-, biztonság- és licenckapu
- Teljesítmény (draft/standard/HQ, hosszú recept, több klip, CPU-only, VRAM-szűk), stabilitás (hibás recept, hiányzó asset/betűtípus/SFX, importhiba, preview-összeomlás, adapter-hiba, cache-sérülés), projektmentés/-betöltés, regresszió, biztonsági audit, License Gate (source és binary distribution), Ubuntu 26.04 amd64 validáció, végső elfogadási jelentés.
- Bizonyíték: szűretlen naplók (R6.3), `cargo xtask ci`, `cargo test --workspace --exclude cfa4-ui --release`, `ruff`, `mypy`, `pytest`, `cfa4-doctor --strict`.
- Kihagyott fizikai teszt: sor a `deferred-physical-tests.md`-be (R1.15).

---

## 7. Biztonság és licenc

- **Import:** nincs automatikus szkriptfuttatás, függőség-telepítés, modell- vagy donor-letöltés; Node/npm/Remotion/React/böngésző nem része a terméknek.
- **Donor-tartalom = adat** (VISION §5): a termék nem futtat donor kódot; a vizsgálat a fejlesztői láncban történik.
- **Licenc:** GPL-3.0-or-later (R3.1); MIT/Apache/BSD/CC0 elfogadható; GPL-2.0-only, AGPL, PolyForm NC, egyedi vagy hiányzó licenc nem kerül a CFA4 kódjába (R3.2). Az AGPL csak külön letöltött, sandboxolt, opcionális workerként jöhetne szóba, ez ebben a tervben nincs. Remotion: a Company License alkalmazhatósága külön jogi vizsgálat tárgya, és csak opcionális, külön jóváhagyott backendként jöhetne szóba (nem része ennek a tervnek). Függőség: `cargo deny check licenses`.
- **Átvett kód:** fájlfejléc és sor a `docs/licensing.md` §5 nyilvántartásban ugyanabban a commitban (R3.1). A recept-adat átvétele licencsorral és attribúcióval.
- **Adat:** a felhasználói adat nem kerül automatikusan külső szerverre; a recept-export a licencelt donor-assetekre csak hivatkozik.
- **Hibatűrés:** minden bemenet ellenséges; hibás recept, médiafájl vagy skill nem rontja a projektet; minden összeomlás-javításhoz regressziós teszt (R2.6).

---

## 8. Kockázatok

| Kockázat | Hatás | Mitigáció |
|---|---|---|
| A donor-számok (152/209/149) nem igazak, vagy sok a demo-only elem | Hamis hatókör | F0 inventory a kapu; a „teljes feldolgozás” az inventory alapján igazolt |
| Sok recept csak valódi 3D-vel értelmezhető | Hiányos katalógus | 2.5D első kiadás; „később” státusz; VISION §8 döntéséig nincs 3D-ígéret |
| Átfedés VFX-001-gyel és TITLE-CREDITS-szel | Párhuzamos rendszer, R1.4 sértés | F0 átfedési jelentés; a döntés a tulajdonosé és a gazdáé |
| SkillEvaluator későbbi szintjei még nem léteznek | A C réteg nem indulhat | F9 előfeltétel; a C réteg ütemezése ehhez kötött |
| MI-határ (12 GB GPU) kizárja a gyengébb gépeket az ügynökből | A tervezői funkciók nem érhetők el | Az A/B réteg AI nélkül teljes; a határ alatt világos állapotüzenet |
| QA-automatika túlzott bizalma | Rejtett kreatív hibák | REVIEW állapot, kontaktlap, kötelező emberi FINAL review |
| Memória és hosszú render | UX-romlás | adaptív minőség, queue, ütemezés, becslés |
| Sok párhuzamos PR (R1.11) | Torlódás | fázisonként egy téma, a gazda ütemezésében |
| Licencsértés az SFX-ekkel | Terjesztési tiltás | License Gate; ismeretlen licenc kizárva |
| Egy tranzakciós modell két használóval (recept és ügynök) | Szerkezeti torzulás | az F4 szerződése a közös; az F9 csak kliens |

---

## 9. Nyitott kérdések és döntések

**Döntés (István, 2026-12-06):** a 9. szakasz D-1…D-10 javaslatait jóváhagyta, a „Javaslat” oszlop tartalma most **rögzített döntés**. Ez a döntések jóváhagyása; a terv egésze és az implementáció indítása külön „jóváhagyva”/„mehet” nyilatkozatra vár (R1.2a). A D-10 döntése: a terv repóba vitele (útvonal, időpont) továbbra is István külön utasítására történik, PR addig nincs.

| Kód | Kérdés | Döntés (jóváhagyott javaslat) |
|---|---|---|
| **D-1** | A donor skillek befogadása: adatként (deklaratív recept/sablon), vagy a termék futtasson izolált skill-kódot? | Adatként. A futtatásos értékelés csak `cfa4_devtools`-ban. (VISION §5 érintetlen) |
| **D-2** | Recept- és produkciós metaadat tárolása | Projektfájl + felhasználói könyvtár; PG csak opcionális tükör a DATA-PG/BacklotHub terv szerint |
| **D-3** | A CPU-only elv hatóköre | A/B réteg; az AI-lépésekre a VISION §5 határa érvényes |
| **D-4** | A Motion Primitive Layer viszonya a VFX-001-hez | Leképező réteg a VfxGraph/kulcskocka-modellre; ne legyen második motor. Átfedési jegy a VFX-gazdának |
| **D-5** | Hova kerüljön a Producer munkaterület a Qt6-ban? | Egy közös munkaterület három panelcsoporttal (Recipes, Production, Agent); külön indítható módról (VISION §2.7) később döntünk |
| **D-6** | Mely donorok kerüljenek az F0 inventoryba? | P1: ShotCraft, Motion Video Skill, OpenStoryline, HyperFrames, OpenMontage, Hypit, motion-skills; P2/P3 csak az F0 eredménye után |
| **D-7** | Az AI Shot Planner és a C réteg ütemezése | Csak a Recipe Engine (F1–F6) stabilizálása és a SkillEvaluator/AI-réteg előfeltételei után |
| **D-8** | Hogyan kezeljük a valódi 3D-kamerás recepteket? | Nem kompatibilis/később, a VISION §8 döntéséig |
| **D-9** | Remotion/HyperFrames opcionális backend-vizsgálata | Nem ebben a tervben; külön, később, külön licenc- és runtime-jóváhagyással |
| **D-10** | A terv útja a repóba (`docs/plans/`) | István dönti el, mikor és milyen néven; addig csak ez a fájl, PR nincs |

---

## 10. Összevont elfogadási kritériumok

A terv akkor tekinthető teljesítettnek, ha mindhárom spec kritériuma teljesül, a következő megfeleltetéssel:

- **Recept/ShotCraft DoD** (Definition of Done 36 pontja): F0–F7 és F12; különösen: inventory-ellenőrzött számok, schema/registry/parser/validator, preview és cache, timeline-adapter, undo/redo, védett kulcskockák, transition/typography/style/SFX, user recipe, AI opcionális, CPU/NVIDIA/AMD/Intel kapuk (C-13 szerint), mentés/betöltés, teljesítmény-, biztonság-, licenckapu, „nincs támogatatlan késznek-nyilvánítás”.
- **Motion Video Skill AC-01…AC-22:** F8.
- **AVS AC-01…AC-20:** F0 (AC-01, 02, 19), F9 (AC-03…06, 14, 15), F10 (AC-07…10, 16), F11 (AC-11…13, 20), F12 (AC-17, 18).
- **Közös:** egyetlen PR sem olvad be gazdai jóváhagyás nélkül; minden fázis saját jóváhagyott terv alapján; a végső „kész” csak a szűretlen naplókkal alátámasztott Final Acceptance Report után.

---

## 11. Folyamat (a repó szabályai szerint)

1. Ez a fájl jóváhagyásra szól. István a D-1…D-10 döntésekről és a terv egészéről nyilatkozik.
2. Jóváhagyás után az F0 indul, **fázisonként** külön ágon (friss `main`-ből, R1.5), külön PR-ban (R1.6), `Munkamenet:` sorral és `Claude-Session:` commit-sorral (R1.9), kész állapotban „Ready for review”-ra jelölve (R1.12).
3. A „Gazda: …” issue a beolvasztandó PR-okkal készül el, amikor lesznek ilyen PR-ok; a `main`-be nem olvasztunk (R1.7).
4. Kockázatos PR (biztonság, kodek, CI, szabályfájl) esetén CodeRabbit-ellenőrzés (R1.13); a skill-intake és a parser biztonsági érintettsége miatt az F1 és az F9 várhatóan ide tartozik.
5. Tervmódosítás után a munka megáll a jóváhagyásig (`coordination.md` §2.10).

*A terv nem állítja, hogy bármelyik fázis megkezdődött vagy elkészült.*

---

**Jóváhagyás (István, 2026-12-07):** a terv egészét jóváhagyta és véglegesítette. Tervmódosítás után a munka megáll a jóváhagyásig (`coordination.md` §2.10).

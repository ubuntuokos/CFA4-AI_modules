# CFA4 AI – összehangolt ütemterv v1.1 (v1.0 VÉGLEGES + OpenSet-LLM és PG sor, 2026-11-28)

**Állapot:** JÓVÁHAGYVA és véglegesítve (István, 2026-11-27, 23:26 CET); a fejlesztés a tervek és szabályok szerint indulhat, a 8. pont válaszai szerint (a #63 beolvadása után). `.md` fájl, **nem PR** (István szabálya). Dátum: 2026-11-27, 22:30 körül (UTC). Az adatok élő GitHub-forrásból, ma ellenőrizve. · **Kiegészítés:** 2026-12-14: az F0 kapu két részre vált, F0-UI és F0-motor (#234 F csomag, H6; István jóváhagyásával).
Alap: `CFA4-AI-200-TERV-002.md` v1.0 (D1–D13 elfogadva), `ADR-0008-kiegeszites-S1-S3-TERVEZET.md` (jóváhagyásra vár), `CFA4-MODEL-MANAGER-001.md` v1.0.

## 1. A lényeg

- **A kód ma a beolvasztási gazdán akad el, nem rajtunk.** A CFA4-AI_modules repóban mind a 9 AI-tervi PR nyitva van (#61, #58, #50, #52, #57, #59, #63, #60, #62), a Gazda #1705 összesítőnek nincs egyetlen hozzászólása sem. A cargo-deny-t javító **AI #61 még nincs bent**, ezért a repó main piros ezen a jobon.
- **A modellkezelő hátralévő részeit (MM-F2 folytatás, modelscan runner, llmfit, PG táblák, Qt6 UI) még nem indítottam el**, mert az engedély feltétele (és a koordinátor kérése) az, hogy az AI #63 előbb beolvadjon. Ha folytatni akarod a #63 beolvadása nélkül, kérek egy külön „mehet"-et, és a #63 tetejére épített ágon kezdem (lásd 4. pont).
- A V1-B Silero GUI-független része **kész és bent van a mainben** (CFA4 #1682, #1762). A maradék nyitott pontjai nem kódhibák, hanem valódi modellt és emberi beszédmintát igényelnek (3. pont).
- Az AI-F0 kapura váró munkát nem kezdem el, csak listázom (5. pont).

## 2. Tényleges állapot (GitHub, 2026-11-27)

### CFA4-AI_modules (nyitott)
| PR | Tartalom | Állapot / blokkoló |
|---|---|---|
| #61 DEPS-1 | chrono helyett jiff (RUSTSEC-2026-0543) | CI zöld (nov. 22.), **ez nyit mindent**, még nem olvadt be |
| #58 LIC | AGPL csak választható, külön folyamatú worker | cargo-deny piros #61 előtt |
| #50 ACS-3 | tájékoztatási kategória, arany kimenet, ADR 0008 frissítés | #61; rebase kellhet |
| #52 ACS-4/5/7 | ACS lezárás, motoroldal, referenciagép | #50 után; párja SDK #17 |
| #57 AI-F5 | V1-B és a modellkezelő terve (MM-001 v1.0) | #61; előfeltétele #63-nak |
| #59 ADR 0008 | hiányzó pontok (ComfyUI, device id, §10–11) | #50, #52 (ugyanaz az ADR) |
| #63 MM-F1 | `cfa4-ai-models` típusok, katalógus, hely, import (47 teszt) | `blocked`; #57, #61; a teljes CI a `cfa4-full-validation` címkére fut |
| #60, #62 | Qt6 felület leírás; CLAUDE.md javítás (docs) | függetlenek |
| #17, #55/#56/#64 | elavult kdenlive-parity doc; dependabot (cargo 28 frissítés, actions 6) | sorrendtől független; dependabot az #61 után |

### CFA4-sdk (nyitott)
| PR | Tartalom | Megjegyzés |
|---|---|---|
| #15 S14 | gazdajelentés 4, manifest 7 | független |
| #17 S15 | `batch_key`, `awaiting: licencelfogadás` | #15 után; párja AI #52, CFA4 #1584 |
| #18 GATE-1 | `cfa4-gate` aggregátor az SDK CI-ban | **új, nincs a #1705-ben**; független |
| #16 | dependabot | sorrendtől független |

### CinemaFundArchitecture4 (az AI-tervhez tartozók)
- **Beolvadt:** #1629 (PG-2), #1682 (Silero), **#1762** (Silero Qt6 + Whisper-előszűrő, 2026-11-23), **#1766** (PG-4 író napló, 2026-11-23). A #1705 lista 13b/13c sora ezért elavult.
- **Draft, vár:** #1584 (ACS-8 licencelfogadás és modell-batch; „behind" a mainhez, SDK #17 és AI #52 után), #1656 (AI-TRAIN D5; a tanítási terv #1553 már bent van).
- A többi nyitott CFA4 PR (DCP, BacklotHub, VVC, Kdenlive, HRTF stb.) nem ehhez a projekthez tartozik; ezek sorrendje a saját szálaiké.

### Jóváhagyás alatt álló dokumentumok (nem PR)
`ADR-0008-kiegeszites-S1-S3-TERVEZET.md` (S1 típus/képesség, S2 időbeli konzisztencia, S3 jobosztályok): **István jóváhagyására vár**; csak utána lesz belőle az ADR-0008-ba vezetett szöveg, és azt is a Gazda-rendben.

## 3. V1-B Silero – mi maradt, és mi nem kód

Bent van: VAD mag (`vad::silero`, feature `silero`), `audio.detectSpeech`, `speech.vadModel`, `speech.downloadVadModel`, Qt6 „Speech model" érték licenctick+letöltés, Whisper-előszűrő, kihagyó acceptance tesztek.

| Nyitott pont | Mi kell hozzá | Ki |
|---|---|---|
| ±32 ms tűrés valódi emberi beszéden | valódi minta (az öt wav csak tesztre, env-változós fixture) + a modell | CI/referenciagép, István mintája |
| `silero` acceptance a modellel | modell a CI-ban vagy a referenciagépen; a felhasználó tölti le | referenciagép |
| Első valódi letöltés: URL/SHA-256 ellenőrzése | PyPI wheel-ből származik, a GitHub tag azonosság ellenőrizetlen | a felhasználó az első letöltéskor |
| Tartós, egyszeri licenc-elfogadás | modellkezelő (MM-F2/F3) – ide kapcsolódik | MM-sor, #63 után |
| `cargo deny` a Silero ágra | futtatás | CI |

Új kódos Silero-munka most nincs; a modellkezelő zárja a tartós elfogadást.

## 4. Modellkezelő (AI-F1) – hátralévő munka, a #63 beolvadása után

Engedély: István, 2026-11-23, egyszeri, csak a GUI/egui-független részekre. Egy szálon, sorban (nincs párhuzamos, átfedő szál):

| Lépés | Tartalom | Függ |
|---|---|---|
| MM-F2b | PG `ai.model*` táblák (migráció, `down` van), `cfa4-store` | #63 beolvadt; a P15 CI-sor (CFA4 #1865) jó hozzá |
| MM-F2c | store explicit áthelyezése parancsra, modellenkénti tárhely (AC-25) | #63 |
| MM-F3b | modelscan futtató: zárt folyamat, karantén, naplózott felülbírálás, telepítés egyszeri jóváhagyás után (D11, AC-28) | MM-F2b |
| MM-F3c | llmfit-core könyvtárként, rögzített verzió, csak fit/plan/HardwareProfile, hálózat nélkül + CI teszt (D10, AC-27) | #63; ACS hardverprofil |
| MM-F4 | letöltés mint `cfa4-tasks` feladattípus a meglévő `cfa4-fetch`-csel; folytatás (resume) új munka | CFA4 #1584 (licencelfogadás/batch) |
| MM-F5 | tartós licenc-elfogadás, hiányzó modell = javaslatkártya (soha auto-letöltés) | MM-F2b, #1584 |
| MM-UI | Qt6 modellkezelő felület (`python/cfa4_qt/`, csak Qt6, az egui-hoz nem nyúl) | #63 (a motorparancsok); István 2026-11-27: az egui nem akadály |

Ha István a #63 beolvadása előtt kéri a folytatást: ág a #63 fejéről (`claude/project-thread-…`), külön PR a #63-ra rakva; a gazda a #63 után olvasztja. Ezt csak kifejezett „mehet" után csinálom.

## 5. Az AI-F0 kapura váró munka (javítva: István 2026-11-27, „nem az egui-ba írsz, hanem a Qt6-ba")

**Javítás:** az új UI-munka kizárólag a Qt6 felületre készül, az egui-t nem érinti, ezért az egui eltávolítása (ADR-F8) a Qt6 UI-munkát nem blokkolja. Az ADR-F8 csak az egui kivételét jelenti, nem az AI Qt6 felületét. Az alábbi lista „F0-ra vár” címkéit ennek megfelelően kell érteni: a kapu a motor/worker-részekre és István indítási engedélyére vonatkozik, az UI-részekre nem.

Az F0 kapu két részre vált (#234 F csomag, H6; István jóváhagyása 2026-12-14):

| Kapu | Feltétele | Mi vár rá |
|---|---|---|
| **F0-UI** | Qt6 kész: a négy qt-parity sor (1.9, 1.10, 4.14, 5.5) zöld. Az egui eltávolítása (ADR-F8) **nem** feltétele; az egui kivétele külön teendő (5.1 pont). | Qt6-oldali AI-munka, külön indítási engedéllyel |
| **F0-motor** | Worker-oldali indítási engedély a tulajdonostól | AI-F2–F6 motor- és worker-részei |

Várakozik az F0-UI-ra:
- MM-UI (Qt6 modellkezelő), a Qt6 AI-felület (`docs/ai/qt6-ai-felulet.md`, AI #60 előkészítés)

Várakozik az F0-motorra:
- AI-F2: jobtár, S3 jobosztályok, SDK-oldali időbeli konzisztencia (T6)
- AI-F3: wav2vec2 angol feliratillesztés, HT-7 (referenciaszöveg Istvántól)
- AI-F4+: adapterek, worker-burkolók, ComfyUI kezelt telepítés (ADR-0008 §11), saját tanítású modell (TR-F1: a tanítási terv beolvadt, de az AI-F1 modellkezelőnek a mainen kell lennie)
- A 32 képesség leírói és a mért lefedettség („hány típus érhető el mért képességgel", ma 0)
- T5 licencvizsgálat az Elsődleges jelöltekre, kapunként
- T2 HT-2/3/4 hangminta-tesztek: nem AI, de külön indítási engedély kell

### 5.1 Qt6-ba írt AI-munka ütemezése (István 2026-11-27)

Nem blokkolja az egui eltávolítása (F0-UI): MM-UI (modellkezelő), Qt6 AI-felület (`docs/ai/qt6-ai-felulet.md`: feladatsor, licenc-elfogadás, modellválasztó, job-állapotok), a hozzájuk tartozó `cfa4-qt` tesztek. Sorrend: MM-UI első (#63 parancsai), utána a feladatsor/licenc felület (CFA4 #1584 után), majd a többi képesség-felület, ahogy a motoroldal megjelenik. Az F0-motor kapu (motor/worker-oldali AI-F2–F6) külön indítási engedélyt kér továbbra is.

## 6. Javasolt beolvasztási sorrend (a #1705-be is bekerül)

**A. CFA4-AI_modules**
1. AI #61 (jiff, cargo-deny) → 2. #58 → 3. #50 → 4. #52 → 5. #57 → 6. #59 → 7. #63 → 8. #60, #62 (bármikor, docs)
Dependabot (#56, #64, #55) és #17: az #61 után, sorrendtől függetlenül. A #61 beolvadása után a többi AI PR-on a CI újrafuttatása kell.

**B. CFA4-sdk**
SDK #15 → #17; **#18 (GATE-1)** és #16 bármikor, függetlenek.

**C. CinemaFundArchitecture4**
(#1762, #1766 beolvadt.) #1584 és #1656 csak ha István „Ready for review"-ra állítja; #1584 előtt SDK #17 és AI #52, és rebase kell.

**D. Új munka (az #63 után)**
MM-F2b → MM-F2c → MM-F3b → MM-F3c → MM-F4 → MM-F5, mindegyik külön PR, a #1705-ben új sorral; MM-F4 a #1584 után.

## 7. Függőségi vázlat

```
AI #61 ─► #58 ─► #50 ─► #52 ─► #57 ─► #59 ─► #63 ─► MM-F2b ─► MM-F3b ─► MM-F5
                 │       │                       └► MM-F2c      └► (MM-F3c) ─► MM-F4*
                 │       └─► SDK #17 ─► CFA4 #1584 ─────────────────────────────┘
SDK #15 ─► #17        SDK #18, #16, AI #60, #62: függetlenek
F0-UI (Qt6 kész) ─► MM-UI; F0-motor (indítási engedély) ─► AI-F2…F6, ComfyUI, TR-F1
```
(* MM-F4 a #1584 beolvadása után.)

## 8. Döntések Istvántól (megválaszolva 2026-11-27)

**Válaszok:** (1) ADR-0008 kiegészítés S1–S3 jóváhagyva. (2) Várunk a gazdára: az MM-sor és az MM-UI is a #63 beolvadása után indul, nem épül a #63 ágára. (3) Az ADR-F8-at István jelzi, ha sorra kerül; a gazdával intézi. (4) A gazda-kiesés esetét István jelzi, ha kell.

Az eredeti kérdések:

1. **Jóváhagyod az ADR-0008 kiegészítést (S1–S3)?** Ha igen, mehet a Gazda-rendbe, de csak külön kérésre kerül PR-ba.
2. **A #63 beolvadása előtt indítsam az MM-F2b-t** a #63 tetejére épített ágon, vagy várjak a gazdára? (Az ajánlásom: várjak, mert a gazda hetekre is eltűnhet, de az MM-sor hossza miatt ez nálad a sebesség kérdése.)
3. **Az egui-eltávolítás (ADR-F8)**: mikor kéred a külön jóváhagyási dokumentumot a négy 🟡 sorral?
4. Szólj, ha a gazda tartósan nem érhető el: ilyenkor a 2026-11-07-i egyszeri mintára kérhetsz beolvasztást ebben a szálban (a #61-gyel kezdve).

## 9. Mit nem csináltam

- Nem olvasztottam be semmit, nem nyitottam PR-t és nem indítottam új szálat.
- A CI-állapotot a PR-ok utolsó futásából olvastam (az #61-é 2026-11-22-i); a gazda beolvasztás előtt friss futást kér.
- Az adatmodell és a licencelvek (CFA4 nem terjeszt modellt, nincs kereskedelmi verzió, CUDA 12.x/13.x) változatlanok.


---

## 10. Kiegészítés 2026-11-28: OpenSet-LLM sor és PG sor (v1.1)

**Miért:** István 2026-11-28: minden szál értelmezze újra a feladatát a megváltozott AI-tervek (200-as terv v1.0, ADR-0008 S1–S3, **CFA4-DEV-OPENSET-LLM-002 v2.0 FINAL**) fényében. Élő állapot (2026-11-28 reggel): az AI repóban továbbra is minden AI-tervi PR nyitva van (#61 még nincs bent, #63 nyitott, a CI-k nov. 22-i futások). Semmi nem olvadt be az AI-sorból.

### 10.1 Az OpenSet-LLM sor (LLM-F0…F8) beillesztése

Terv: `CFA4-DEV-OPENSET-LLM-002.md` (v2.0 FINAL, D1–D15 elfogadva). Kód és PR csak külön „mehet”-re (D13); az LLM-F0 kód nélküli és már részben kész (`CFA4-LLM-F0-JEGYZOKONYV-2026-11-28.md`: licenc/patch/függőségi fa kész; nyitott: AVX2-mérés a referenciagépen, `vendor/hash` licencszövegek, kernel-helyesség).

| Kapu | Előfeltétel a terv szerint | Állapot ma | Ebben az ütemtervben |
|---|---|---|---|
| LLM-F0 (audit, nem kód) | jóváhagyott terv | git-ből kész rész; mérés nyitott | folyamatban, `.md`; mérés a referenciagépen István/gép dolga |
| LLM-F1 SDK (S16: `runtime.kind = llamacpp`, tokenfolyam) | SDK #15/#17 beolvadt; D4 | SDK #15/#17 nyitott | **az SDK-sor után** (B. sor) |
| LLM-F2 worker | AI-F2 worker-felügyelő; D3 | nincs; F0-motor: külön „mehet” | AI-F2 után, külön engedély |
| LLM-F3 sor és modell | **AI #63** + MM-F2b, F3c, F4, F5; PG-alapú ütemezés | MM-sor a #63-ra vár | az MM-sor és a PG-sor **után** |
| LLM-F4 csomagolás | LLM-F2 | – | párhuzamosan az F2-vel |
| LLM-F5 magyar mérés | LLM-F2 | – | az F2 után; küszöböt István hagyja jóvá (D10) |
| LLM-F6 MI-bekötés | `mi` séma + pgvector, LLM-F3, F5 | `mi` nincs elkezdve | PG-sor vége után |
| LLM-F7 Qt6 | motorparancsok (F3) | egui nem akadály | F3 után |
| LLM-F8 lezárás | mind | – | – |

**Következmény a sorrendre:** a modellkezelő sor (#63 → MM-F2b…F5) és a PG-sor mostantól **közös előfeltétele** az LLM-F3-nak, ezért ezek elsőbbséget élveznek az LLM-kapukkal szemben. Az LLM-F2 (worker) a `cfa4-ai-workers` (AI-F2) létezésére vár: ez az első olyan AI-tervi elem, amely új motoroldali engedélyt kér, ha a #63 beolvadt és az MM-sor halad.

### 10.2 PG-sor (másik szál viszi; csak az összehangolás miatt itt)

A PostgreSQL-előrehozást másik szál vezeti (`CFA4-PG-ALLAPOT-ES-ELOREHOZAS-2026-11-27.md`, Gazda #1705 megjegyzések). Sorrend: #1916 (**beolvadt**, ab6343f2) → #1920 (PG-2 kapuk) → #1922 (D-5 uuid) → DB-vezérelt ütemezés (új PR, **a #1584 elé**) → PG-3 kapu → `registry` → `mi` + pgvector. **Az én MM-F2b (PG `ai.model*` táblák) erre épül:** a migrációk a v7 (D-5) után jönnek, hogy ne ütközzenek a `cfa4-store` `lib.rs`/migrációs sorrendjével; ezt a szálak között egyeztetni kell, nem párhuzamosan írni.

### 10.3 Frissített teljes sorrend (összefoglaló)

1. **AI repó:** #61 → #58 → #50 → #52 → #57 → #59 → #63 → #60, #62 (változatlan).
2. **SDK:** #15 → #17; #18, #16 független. (LLM-F1 ezek után.)
3. **CFA4, PG-sor:** #1916 ✔ → #1920 → #1922 → DB-vezérelt ütemezés → #1584 (rebase, ha Ready) → PG-3 kapu → registry → mi + pgvector.
4. **Új MM-sor (a #63 után, a PG v7 után):** MM-F2b → MM-F2c → MM-F3b → MM-F3c → MM-F4 → MM-F5; MM-UI (Qt6) a #63 után.
5. **LLM-sor:** LLM-F1 (SDK-sor után) ∥ LLM-F4; LLM-F2 (AI-F2 után); LLM-F3 (MM + PG után); LLM-F5; LLM-F6; LLM-F7; LLM-F8.

### 10.4 Változatlan korlátok

Nem olvasztok be; kész kódos PR „Ready for review” + „Gazda: …” issue; minden új PR bekerül a #1705-be; egyetlen PR sem épül még be nem olvadt másik PR ágára; az OpenSet-LLM kód és PR külön „mehet”-re készül (D13); a D15-höz tartozó ADR-0008 módosítás külön PR, jóváhagyás után.

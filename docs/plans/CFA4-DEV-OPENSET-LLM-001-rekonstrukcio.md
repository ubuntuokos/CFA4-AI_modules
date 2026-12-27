# CFA4-DEV-OPENSET-LLM-001 – újraírás (rekonstrukció) – VÉGLEGES (helyettesítve: 002 v2.0 FINAL)

> **VÉGLEGESÍTVE: István jóváhagyta a teljes tartalmat (2026-12-06 17:52 helyi idő).**


**Állapot:** JÓVÁHAGYVA ÉS VÉGLEGESÍTVE (István, 2026-12-06 16:48Z, „jóváhagyom véglegesítsd”). Helyettesítve: DEV-OPENSET-LLM-002 v2.0 FINAL. `.md` fájl, **nem PR**. Kód nem készült, semmi nem lett beolvasztva vagy címkézve.
**Dátum:** 2026-12-06. **Megrendelő:** István (2026-12-06 15:49Z, „igen írd újra”).
**Hely:** az AI-tervek helye a `ubuntuokos/CFA4-AI_modules`; jóváhagyás után oda kerül (az AI-leltár 4. lépése szerint, másolással), az editorban a hivatkozás marad.

## 0. Mi ez, és mi nem (őszintén)

Az eredeti **CFA4-DEV-OPENSET-LLM-001 v1.0** (István, 2026-11-28) szövege a régi tárolóval együtt elveszett; sehol nem található meg (az editor, az AI_modules 59 ága és a project-files átnézve az AI-leltár szerint). Ami megmaradt: a **DEV-OPENSET-LLM-002 v2.0 FINAL** (`CFA4-editor/docs/plans/CFA4-DEV-OPENSET-LLM-002.md`) és az **F0-jegyzőkönyv** (`…-002-F0-JEGYZOKONYV.md`), amelyek az 1.0-t elemzik és javítják, ezért több állítását szó szerint idézik.

Ez a dokumentum ezért **nem az eredeti szöveg visszaállítása**, hanem:
1. az 1.0 **idézhető tartalmának** összegyűjtése a 002-ből (2. fejezet; minden sor mellett a forrás);
2. annak megjelölése, ami **nem rekonstruálható** (3. fejezet, „nincs forrás”);
3. javaslat, hogyan kezeljük a 001-et a 002 mellett (4. fejezet).

Tartalmat nem találtam ki. Ahol a 002 csak a *javítást* adja és az eredeti állítás nem látszik, azt jelzem.

## 1. A terv célja (a 002-ből visszaolvasva)

- **Cél:** helyi (offline) LLM futtatása **CPU-n**, az OpenSet-LLM (`opensetlabs/openset-llm`, MIT; kernel- és futásidő-foltcsomag a PrismML llama.cpp-elágazásra, egy támogatott modellel: Ternary-Bonsai-2-27B) gyorsított motorjával, a CFA4-be integrálva.
- **Alap:** István 2026-11-28-i 1.0-s terve; ennek elemzése lett a 002 (002 fejléc: „Alap: a CFA4-DEV-OPENSET-LLM-001 v1.0 (István, 2026-11-28)”).
- **Az 1.0 iránya** a 002 szerint „jó” (002 §1), de négy pontban ellentmondott az elfogadott döntéseknek és három pontban újraírta, ami már megvan.

## 2. Az 1.0 idézhető tartalma (forrás: 002 §3 C1–C16 táblája és hivatkozásai)

Jelölés: „1.0 pont” = az 1.0-ban a 002 által megadott szakasz- vagy azonosítószám.

| 1.0 pont | Az 1.0 állítása (a 002 szerint) | A 002 javítása |
|---|---|---|
| 1.1, AC-02, 7.1 | „GPU nélkül képes inference-re”; „GPU nélküli rendszer alapértelmezett nyelvi backendje” | Nincs GPU nélküli AI-út (ADR-0008 §3, MM-001 §6); a CPU-út kiegészítő hely a 12 GB VRAM / 16 GB RAM padló fölött (C1, D1, 4.8) |
| 3.1 | CPU/GPU hibrid feladatmegosztás | Első körből kimarad (C15) |
| 3.2, 7.1 | a CPU-backend „a normál feladatválasztás része”, „GPU túlterhelésekor javasolt”, automatikus választás | Nincs csendes tartalék; képességenkénti beállítás vagy javaslatkártya (C2) |
| 4, P3 | saját CPU-felismerés | ACS-1 hardverfelmérés; csak az ISA-jelzők (AVX2, AVX-512 VNNI/VBMI, AVX-VNNI) hiányoznak (C5) |
| 5, P2 | saját modellregisztráció, kompatibilitás, betöltés/felszabadítás | Modellkezelő (MM-001), llmfit kötelező (C6) |
| 5.3 | nincs duplikált cache | a donor `resume` állapota és az MTP-graft ütközik vele; `resume` alapból ki (C7) |
| 6 | saját „Inference API Adapter”, a motor OpenAI-kompatibilis HTTP-API-ja | egyetlen felület a worker-protokoll (JSON-lines, Unix-socket); a gyermek-API szigetelt névtérben, API-kulccsal (C3) |
| 8, P4 | saját Scheduler és Queue: prioritás, CPU-limit, becsült idő, megszakítás | `cfa4-tasks` (P0/P1/P2/R, négy indítási mód); P4 törölve (C4) |
| 8 | négy üzemmód: Kímélő, Normál, Teljesítmény, Ütemezett | leképezés `cfa4-tasks` foglalásra és `StartMode`-ra (002 4.3) |
| 9, 14 T5 | a nyelvi modell „query-strukturálást” végez, pgvector-magyarázatot ad | az LLM opcionális réteg, JSON-t ad, a tervező validálja; nincs közvetlen SQL (C10) |
| 11.1 | megjelenítendő felületi elemek (a lista szövege nincs meg) | változatlanul átvéve, kiegészítve (002 4.6) |
| 13 | „licencaudit sikeres” kapu; „redisztribúció csak ellenőrzés után” | a modell licence nem blokkol; blokkoló csak kód/függőség GPL-szabály és integritás (C8) |
| 14 T0–T7 | tesztkészlet T0–T7; T2: OpenAI-kompatibilitás validálása | T2 a worker-protokollra (C9); javított T0–T7 a 002 §8-ban |
| AC-01…18 | elfogadási kritériumok (a 002 átírja/pontosítja őket; AC-19, AC-20 új) | 002 §8 táblázata megadja a javított változatot és a „változás” oszlopot |
| 1.1 | magyar nyelvű feladatok tesztelése | közös MI-001 DEV-17 készlettel (C16) |
| 20.3 | az upstream módosítása nem cél | átvéve a VISION megfogalmazásába (C11) |
| 2, repó | a donor neve „OpenSet Labs” | a tényleges szervezet: `opensetlabs` (002 §2) |

A 002 §8 AC-táblázata az AC-01…18 tárgyát is megadja a javított alakban (Linux amd64; ISA-felmérés; egy Modellkezelő; a worker-protokoll mint egyetlen felület; offline; nincs automatikus letöltés; Qt6 felület; `cfa4-tasks`; CPU-szám állítható; magyar minőség; MI; GUI nem fagy; backendhiba kezelt; licenc; nincs felhőváltás; csomagolás; napló). **Az 1.0 AC-szövegei szó szerint nem ismertek**, csak a javításuk.

## 3. Ami nem rekonstruálható („nincs forrás”)

- Az 1.0 **teljes, eredeti szövege**, fejezetbeosztása és számozása (csak a fent idézett szakaszszámok ismertek: 1.1, 2, 3.1, 3.2, 4, 5, 5.3, 6, 7.1, 8, 9, 11.1, 13, 14, 20.3 – a 20-as fejezet létezése alapján az 1.0 legalább 20 fejezetes volt).
- A P1–P4 jelölésű pontok közül csak a P2, P3, P4 tartalma ismert; **P1: nincs forrás**.
- A 14. fejezet T1, T3, T4, T6, T7 eredeti szövege: **nincs forrás** (csak a javított változat a 002-ben).
- A 11.1 felületi lista pontos tartalma: **nincs forrás**.
- Az 1.0 kockázati, ütemezési, hatókör-, döntési fejezete és mellékletei: **nincs forrás**.
- Az 1.0 „jóváhagyott” állapotának pontos feltételei: **nincs forrás** (a 002 csak annyit mond, hogy István 2026-11-28-án adta).
- Az AI-leltár szerint az `ai/*`, `claude/*` ágakon sincs nyoma („hiányzik”).

## 4. Javaslat — ELFOGADVA (István, 2026-12-06 17:48)

A 002 **v2.0 FINAL, jóváhagyott** (István 2026-11-28 07:49Z) és az 1.0 minden műszakilag érvényes elemét már tartalmazza javított alakban; az 1.0-ból **nincs olyan elem, ami a 002-ből hiányozna és ne lenne ismert**. Ezért ajánlom (**elfogadva**):

1. **[ELFOGADVA]** **A 001 pótlása e rekonstrukcióval, „történeti, helyettesített” állapotban:** a fájl az AI_modulesba kerül `CFA4-DEV-OPENSET-LLM-001-rekonstrukcio.md` néven, fejlécében „helyettesítve: 002 v2.0 FINAL”. Így a 002 „Alap” hivatkozása nem lóg a levegőben.
2. **[ELFOGADVA]** **Nem készül új, önálló v1.0** (ahhoz kitalált tartalom kellene).
3. Ha István mégis az eredeti 1.0-t akarja, azt csak ő tudja pótolni (ha van másolata, pl. e-mailben vagy a gépén): kérem, tegye a `/mnt/project-files/uploads/` alá, és az alapján javítom ezt a dokumentumot.

## 5. Kapcsolódó (nem ennek a tervnek a döntése)

- A 002 a CFA4-editor `docs/plans/` alatt van; az AI-leltár 4. lépése szerint másolással kerül az AI_modulesba (a 3. döntés után). Az ADR-0008 számütközés rendezése (AI_modules marad ADR-0008) a 002 hivatkozásait nem érinti.
- A 002 F0-jegyzőkönyve részleges (a referenciagépes AVX2-mérés, a `vendor/hash` licencszövegek, a kernelek numerikus igazolása nyitott); ez a 002 teendője, nem ezé.

## 6. Mit nem csináltam

Nem írtam kódot, nem nyitottam PR-t, nem címkéztem, nem olvasztottam, nem másoltam fájlt a repókba. A 002-t és az F0-jegyzőkönyvet teljes egészében, az `ai-orchestration` mappában és az editor fájljaiban 001-hivatkozásra kerestem (csak a 002 fejléce hivatkozik rá); az AI-leltárt elolvastam.

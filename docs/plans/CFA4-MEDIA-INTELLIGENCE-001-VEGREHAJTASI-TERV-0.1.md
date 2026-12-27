# CFA4-MEDIA-INTELLIGENCE-001 — Végrehajtási terv 0.1 (JÓVÁHAGYVA 2026-11-24)

> **Kanonikus példány: [CFA4-Plans `CFA4-editor/docs/plans/CFA4-MEDIA-INTELLIGENCE-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-MEDIA-INTELLIGENCE-001.md); ez a másolat nem érvényes** (az összevont projekt-tervfájl fejezete lett; István, 2026-12-19, CFA4-PLANS-DUPLIKACIO-001 10. fejezet). A szöveg alatta változatlan.


**Státusz:** JÓVÁHAGYVA István által 2026-11-24-én, a javítások és kiegészítések átvezetése után (H1–H10 javaslatok, D1–D8 az ajánlás szerint, F0.1/H1/D2 törölve, 2.4 és 9. pont beírva). **Az F0 dokumentumai kész; a fejlesztés (F1) 2026-11-25-től kezdhető** (István jóváhagyta a [hézagrendezési tervet](CFA4-MEDIA-INTELLIGENCE-001-F0-HEZAGRENDEZES-0.1.md), és kimondta: kezdhető a fejlesztés). Az F0.5–F0.8 ([licenc- és méréstervek](CFA4-MEDIA-INTELLIGENCE-001-F0-5-8-LICENC-MERES-TERV-0.1.md)) jóváhagyása párhuzamosan nyitott; az F2 (magyar ASR kapu) és az F3 (modellek) ezekre épül.
**Készült:** 2026-11-24, a `main` fe96750a állapota alapján. **Tulajdonos:** ubuntuokos.
**Forma:** Markdown-fájl, nem PR (István szabálya: a tervet sosem PR-ben nyújtjuk be, hanem jóváhagyásra .md-ben).
**Alap:** [`docs/plans/CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md`](../../docs/plans/CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md) (jóváhagyott, a `main`-ben van). Ez a dokumentum **nem írja át** a FINAL 2.0-t: a célokat, a képességeket (DM-01–18, MI-01–18), a fázisokat és az elfogadási teszteket (AC-01–20) változatlanul hagyja, és ráépít egy végrehajtható ütemet, a repó mai állapotának leltárát és a döntési pontokat.

---

## 1. Fő megállapítás

1. **A Media Intelligence terv már létezik a repóban**: FINAL 2.0, jóváhagyva, a `main`-ben (#1558, 2026-11-22, a CFA4 mai szabályaihoz igazítva). Végrehajtási engedély **nincs**.
2. **Kód még nincs**: nincs `cfa4-mi-*` crate, és a `mi` PostgreSQL-séma sincs a migrációkban (`crates/store/src/migrate.rs` csak a `tasks`, `ai`, `cache` sémát hozza létre).
3. A terv több alap-összetevője **már megvan** (átirat, jelenetfelismerés, feladatsor, tároló, útválasztó, homokozó), ezért a hiányzó rész főleg az **összekötés, az index és a keresés**, nem az AI-modellek megírása.
4. Amit a feladat kulcsszavai közül kerestem (sajtófigyelés, média monitoring): **a repóban a „Media Intelligence” kizárólag a helyi multimédia-kereső és tartalomértelmező rendszert jelenti**, nem külső sajtófigyelést. Ha István sajtófigyelést is szeretne, az új hatókör (lásd D8).

## 2. Mi van már a repóban (leltár)

### 2.1 Tervek és döntések

| Forrás | Mit mond a Media Intelligence-ről |
|---|---|
| `docs/plans/CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md` | A teljes terv: 18 CFA3-képesség, 18 funkció, 15 logikai modul, séma, keresés, graph, Qt6 UI, fázisok F0–F5, 20 elfogadási teszt, 20 munkacsomag. Fejlesztés NINCS engedélyezve. |
| `docs/plans/CFA4-TASKSTORE-PG-001.md` §4 | A `mi` séma és a pgvector: `mi.asset`, `mi.segment`, `mi.transcript`, `mi.tag`, `mi.embedding_model`, `mi.embedding`; modellenkénti részleges HNSW; indexelés `tasks` feladatként (P2/P1). Ütemlépés: **PG-4**. |
| `docs/plans/CFA4-DATA-PG-001-1.0.md` §4.5 | A `mi` séma részletes oszlopai, `mi.project_link`, `mi.face_consent`, D-6 (modellenkénti DDL futásidőben, `SET ROLE cfa4_owner_mi`). |
| `docs/adr/ADR-0006-backlothub-postgresql.md` | PostgreSQL 18 + pgvector a `cfa4` klaszterben, `cfa4-store`. |
| `docs/plans/CFA4-AI-MODEL-TRAINING-001.md` | D5: a Media Intelligence hivatkozása; TR-F10 integráció (magyar lekérdezés-értelmezés, metaadat). Az `mi` séma függőség (PG-4). |
| `docs/gaps.md` G12, `docs/target-app-parity.md` | „media-intelligence search” hiányzó funkcióként. |
| `docs/plans/OBJECT-MASK-PLAN-001`, `CFA4-VIDEO-EXTERNAL-SOURCES-001`, `CFA4-GREENSCREEN-…`, `CFA4-VVC-PLAN-001`, `CFA4-DNEG-…` | Mellékes említések (objektumcímkék, forrásnyilvántartás), nincs önálló MI-követelmény. |

### 2.2 Kód, amire építeni lehet

| Összetevő | Hely | Állapot (a README/kód alapján, mérés nélkül) |
|---|---|---|
| Beszédfelismerés, szóidők, diarizáció, VAD | `crates/speech` (`cfa4-speech`) | Whisper candle-on (feature `whisper`, alapból ki), Silero VAD, MFCC-klaszteres beszélőcímkék, előszűrő. **Magyar WER nincs mérve.** A kiadásokban az átirat ki van kapcsolva (G19). |
| Jelenethatár-felismerés | `crates/engine/src/scene_detect.rs` | Megvan, tesztekkel. |
| Objektumkövetés | `crates/objtrack` | Megvan (alap a MI-04/MI-06-hoz, nem detektor). |
| Feladatsor, ütemező, erőforrás-keretek | `crates/tasks`, `crates/store/src/tasks` | Megvan (P1/P2 osztályok, ellenőrzőpont, GPU-memória). |
| PostgreSQL-tároló, migrációk, szerepek | `crates/store` | `tasks`, `ai`, `cache` séma kész; **`mi` nincs**; pgvector-kezelés nincs. |
| Útválasztó (CPU/GPU/FFmpeg/GStreamer) | `crates/route` | Megvan. |
| Homokozó a modell-workereknek | `crates/sandbox` | Megvan (Landlock, seccomp). |
| Letöltő a modellekhez | `cfa4-fetch` (`crates/fetch-client`) | Megvan, jóváhagyásos letöltés. |
| Qt6 felület, `cfa4-cli serve` | `python/cfa4_qt/` | Megvan a keret; **MI-panel nincs**. |
| Jelenlegi keresés | `transcript.search` (`docs/transcripts.md`) | Csak kifejezés-egyezés a `.fcproj`-ban. |

### 2.3 PR-ok, issue-k, ágak

- **#1558** (MI-PLAN, lezárva/beolvasztva): a FINAL 2.0 a repóban. **#1564** (nyitott „Gazda:” issue): a #1558, #1561 és az AI_modules #58 átadása; a #1558 azóta beolvasztva.
- **#1656** (nyitott): AI-TRAIN D5 hivatkozás a Media Intelligence tervre.
- **#710/#711**: PG-0 és AI-TRAIN (PostgreSQL-adatréteg).
- **Ágak:** nincs `mi`/`media-intelligence` nevű fejlesztési ág; nincs nyitott MI-implementációs PR.

### 2.4 Referenciabemenetek az FA3/CFA3 docs mappákból (kereséshez kapcsolódó leírások)

**Státusz:** István kérésére (2026-11-24) kigyűjtve a `ubuntuokos/Final-Architecture-v3.0` `docs/` és a `ubuntuokos/CFA3-CinenemFoundArchitecture3` `docs/` mappájából. **Csak referencia, nem bizonyíték és nem követelmény**: a fájlok maguk is „nincs fizikai megvalósítás ellenőrizve” jellegű tervek, a CFA4 szabályai (VISION, AGENTS.md) felülírják őket. A ChatGPT-hivatkozásokból és a belőlük érkezett feltöltésekből semmi nem került át. A CFA3 `docs/` mappában keresési tartalom nincs (csak irányítási és donor-dokumentumok).

| Forrás (FA3 `docs/`) | Mit mond a kereséshez | Hasznosítás a CFA4-ben |
|---|---|---|
| `FA3-KNOWLEDGE-HYBRID-RETRIEVAL-001.md` | Lánc: RetrievalPlan → szolgáltató → jelölthalmaz → bizonyíték-fúzió → RetrievalTrace. A multimodális bemenet SourceRegion, MediaSegment, TemporalSpan, CrossModalRelation rekordokra vetül; a bináris média az artifact-tárban marad. | Egyezik a FINAL 2.0 §7 (strukturált terv, bizonyíték) és §6 (szegmens/időhorgony) gondolatával; az F0.4 sémajavaslat nevezéktani összevetése. |
| `shared-module-pattern-donor-catalogue.md` (Knowledge Retrieval, Multimodal Source) | Forrástudatos RAG, beágyazás, hibrid keresés, újrarangsorolás, provenance; eredeti + származtatott reprezentációk időbeli illesztéssel. **Elvetett hibák:** rögzített globális chunk-méret/top-k; generáló modell beágyazásként; „videóértés” egyetlen középső képkockából; a natív hangút és az átiratból származót össze kell tartani külön; a modell-kimenet nem futtathat parancsot; a prompt-injection-jelzés nem ad jogosultságot. | F0.6 benchmark és F3 vizuális index tervezési ellenőrzőlista (nincs fix top-k; videóhoz többképkockás mintavétel; külön hang- és átirat-út). |
| `production-import-selective-donor-research-2026-09-29.md` | Az eredeti nyelvű átirat forráshoz kötött, külön verziózott köztes adat; közös szegmensazonosítók; szó/cue/időkód-illesztés előzi meg a fordítást; a kimentett állókép megtartja a forrás PTS-ét és a racionális időalapot. | Egyezik a FINAL 2.0 §6 Tick/PTS elvével; F1 anchor- és időalap-terv. |
| `obsidian-integration.md` | Az index, a darabok (chunk) és a beágyazások **újraépíthető, származtatott vetületek**, nem hiteles adat. Indexelés: tartalomhash, chunk/beágyazás-lineage, tombstone; kötelező időszakos teljes egyeztetés (a figyelő csak trigger); hiányos metaadat fail-closed. | Egyezik a `mi` séma „tisztán származtatott” elvével; F1 újraindexelési és tombstone-szabályok. |
| `pageindex-mcp-current-host.md` | Dokumentumindex/-lekérés szolgáltatói felület (metaadat, struktúra, oldaltartalom); a felhős szolgáltató feltöltése kifejezett jóváhagyáshoz kötött. | Csak minta a Document Bridge-hez (F4); a CFA4 offline-first, felhős út nem része. |
| `donor-change-history-specifications-2026-10-02.md` | Provenance/lineage referenciák (SLSA, in-toto, OpenTelemetry, OpenLineage); explicit forrás→cél lineage, nem „mindenki mindenkivel” élek. | F0.4 provenance-osztályok és `evidence` tábla tervezése; nem függőség. |
| `donor-odbc-sql-vector-media-2026-09-29.md`, `github-video-editor-and-clip-donor-curation-2026-09-28.md` | Csak donor-nyilvántartás (kódot nem lehet átvenni jóváhagyás nélkül; több AGPL, csak minta). | Nem használjuk; a CFA4 licencszabályai (AGENTS.md) az irányadók. |

## 3. Hézagok és ellentmondások (amit a végrehajtás előtt rendezni kell)

> **Elfogadva (István, 2026-11-24):** a H1–H10 hézagokra adott javaslatok elfogadva.


| # | Hézag | Hatás | Javasolt kezelés |
|---|---|---|---|
| H1 | ~~CFA3-szerződések rögzítése~~ **Törölve (István, 2026-11-24):** a ChatGPT-eredetű források nem használhatók; a DM-01–18 csak a repóbeli FINAL 2.0 szövegéből él tovább, külső forrásra hivatkozás nélkül. | – | – |
| H2 | A FINAL 2.0 sémacsoportjai (graph, documents, evidence, revisions, collections, feedback) **nincsenek** a TASKSTORE/DATA-PG `mi` sémában. | A séma bővítése a DATA-PG projektet érinti. | F0.4: sémabővítési javaslat, egyeztetés a DATA-PG-vel (coordination §2.8). |
| H3 | A FINAL 2.0 15 `cfa4-mi-*` modulja logikai felosztás; a meglévő crate-ek (`speech`, `objtrack`, `store`, `tasks`, `route`, `sandbox`) részben ugyanazt fedik. | Felesleges új crate-ek, rétegsértés. | F0.3: crate-térkép `cargo xtask layers` szerint, §4.2 javaslata. |
| H4 | **Nincs magyar benchmark** (ASR WER, lexikai és szemantikus Recall@K). A FINAL 2.0 célszámai „nem mért tények”. | Nem lehet kapukat zárni. | F0.6: korpusz és mérési módszer, referenciagépen. |
| H5 | Az átirat a kiadásokban ki van kapcsolva (G19); a Whisper candle-on CPU-n lassú lehet nagy anyagon. | Az L1 index költsége ismeretlen. | F0.6 mérés a referenciagépen; a modell nem csomagolt, a felhasználó tölti le. |
| H6 | A pgvector-kezelés a `cfa4-store`-ban hiányzik (bővítmény-ellenőrzés, `halfvec`, modellenkénti index). | PG-4 előfeltétel. | F1, a PG-4 lépésnél (csak az `mi` séma kapja a D-6 szerinti jogkiterjesztést). |
| H7 | Nyitott kérdés a `.fcproj`-ban: van-e **stabil projektazonosító** (DATA-PG 4.5, `mi.project_link`). | Projektközi keresés (MI-13), jogosultság. | F0.4 kérdése a DATA-PG projekthez. |
| H8 | A **többfelhasználós jogosultság** a BacklotHub-bal együtt dől el (FINAL 2.0 §11, [nyitott]). | AC-14 részben függ tőle. | Első kiadás: egy helyi klaszter, projektizoláció; a tenant-szint későbbi döntés (D5). |
| H9 | Az ACS-erőforráskezelő specifikációja nincs a repóban (DATA-PG 4.5 is [nyitott]-nak jelöli). | A VRAM/RAM-keretek forrása homályos. | A `cfa4-tasks` jelenlegi erőforrás-keretét használjuk; az ACS-hivatkozást F0 tisztázza. |
| H10 | **Szabályütközés a tervek helyére:** coordination.md §2.11 szerint a CFA4-tervek helye `docs/plans/`, PR-rel; István szabálya szerint a tervet jóváhagyásra .md-ben adjuk, nem PR-ben. | Ellentmondó eljárás. | Ez a dokumentum István szabálya szerint .md-ben készült. Jóváhagyás után a `docs/plans/`-ba kerülés külön tulajdonosi kérdés (D7). |

## 4. Javasolt végrehajtási terv

### 4.1 Elvek (a FINAL 2.0-ból, változatlanul)

Offline-first; CPU-only kötelező, GPU/NPU opcionális és gyártófüggetlen; magyar elsőbbség; nem destruktív; a `mi` séma tisztán származtatott adat (a `.fcproj` nyer); az AI-worker nem írhat autoritatív adatot; a keresés nem függ kötelező LLM-től; a UI és a kodekvalidáció elsőbbséget élvez, a MI nem blokkolhatja a korai kiadást. AGENTS.md §0 (nincs összeomlás): minden bemenet ellenséges, `Result` mindenhol, hostile-teszt az új parancsokra.

### 4.2 Crate-térkép (javaslat, F0.3-ban véglegesítendő)

A cél: a 15 logikai modul közül minél kevesebb új crate. Javaslat:

| Felelősség | Hova kerül |
|---|---|
| ASR, szóidők, beszélők (`mi-speech`) | meglévő `cfa4-speech`; az MI csak adapter |
| Jelenet (`mi-vision` egy része) | meglévő `scene_detect`; embedding/OCR/objektum külön worker |
| Tárolás, migráció, indexgeneráció (`mi-storage`) | `cfa4-store`, új `mi` migrációk |
| Indexer, ütemező, checkpoint (`mi-indexer`) | `cfa4-tasks` feladatfajta (`kind = index`) |
| Modellek, erőforrás (`mi-models`) | meglévő modellkezelő (ADR 0008) és `cfa4-tasks` keretek |
| Mag, API, lekérdezés, keresés, provenance, revízió | **egy új crate: `cfa4-mi`** (belső modulokkal; később bontható, ha a rétegszabályok megkövetelik) |
| Gráf, Document Bridge | F4-ben; először PostgreSQL kapcsolattáblák, külön crate csak szükség esetén |
| Qt6 panel (`mi-qt`) | `python/cfa4_qt/` (nem Rust crate) |

Minden hozzáférés a motor parancsain át (`cfa4-cli serve`), minden widget automatizálási azonosítóval (CLAUDE.md: „everything is a command”, „everything is agent-drivable”).

### 4.3 Fázisok

A FINAL 2.0 F0–F5 fázisait követjük; a méretezés relatív (S ≈ napok, M ≈ 1–2 hét, L ≈ több hét), **becslés, nem mérés**.

**F0 — Audit, szerződések, benchmark (kapu: G0)** — csak dokumentáció és mérés, fejlesztői kód nincs.

| ID | Feladat | Kimenet | Méret |
|---|---|---|---|
| F0.1 | ~~CFA3-szerződések rögzítése~~ **Törölve** (István, 2026-11-24). Helyette lásd a 2.4 pontot: az FA3/CFA3 docs kereséshez kapcsolódó leírásai csak referenciabemenetek, az F0.2 leltár része. | – | – |
| F0.2 | CFA4 komponensleltár (DEV-01): ez a terv 2.2. pontjának mélyítése, a tényleges API-k és hiányok; a 2.4 pont referenciabemeneteinek leképezése a `mi` sémára | leltár a `docs/`-ban | S |
| F0.3 | Crate-térkép és rétegellenőrzés (H3) | döntésjegyzék, `cargo xtask layers` szerint | S |
| F0.4 | `mi` sémabővítés javaslata (H2, H7) a DATA-PG-vel egyeztetve | séma-javaslat, nyitott kérdések listája | M |
| F0.5 | Modelljelöltek licenc- és forrásellenőrzése (FINAL 2.0 §5): minden modellnél `code/dependencies/weights/dataset` | licenctáblázat, AGENTS.md szerint | M |
| F0.6 | **Magyar benchmark** (H4, H5): korpusz, mérési módszer, referenciagépes alapmérés (ASR WER, lexikai és szemantikus Recall@K, p95 keresési idő) | benchmark-leírás és alapmérés; a FINAL 2.0 §13 célszámai ellenében | M–L |
| F0.7 | Magyar lekérdezés-feldolgozás kutatása: ragozás, ékezet nélküli alak, szinonima (pl. szótövezés vagy lexikai index), filmes szakkifejezések | döntési javaslat a „magyar lexikai réteg”-ről | M |
| F0.8 | Fizikai tesztek tervezése (referenciagép, CPU-only futás); kihagyott fizikai teszt a `deferred-physical-tests.md`-be (coordination §2.14) | tesztterv | S |

**G0 kapu:** a megvalósítási szerződések jóváhagyhatók; a tulajdonos jóváhagyja az F1-et.

**F1 — Stabil indexalap (kapu: G1):** canonical ID és anchorok (DM-02, DM-06, DM-07), `mi` migrációk és pgvector-kezelés (PG-4), metaadat-index (L0, MI-01), importált feliratok indexelése, jogosultság és provenance-osztályok, inkrementális újraindexelés (DM-12), egységes Universal Search API és CLI. Kimenet: metaadat- és szövegkeresés CLI-ből, `Tick` időalappal, VFR-helyességgel (AC-13).

**F2 — Első kiadható képesség (kapuk: G2/G3):** magyar ASR → átirat-index (L1), jelenetek, magyar lexikai keresés (AC-01–03), Qt6 dokkolható panel, Source Monitor/Timeline ugrás (AC-12), gyűjtemények és találatátadás (DM-16/17), revíziók (DM-09). **Ez a javasolt első önállóan kiadható szint** (FINAL 2.0 §1).

**F3 — Vizuális és hang (kapu: G4):** szöveg- és képbeágyazás (modellenkénti HNSW), CLAP-típusú hangkeresés, OCR, objektumok (Apache/MIT detektor az alap; AGPL-es YOLO csak opcionális külön worker), automatikus címkék, duplikáció. Modellek a felhasználó letöltésével; arcbeágyazás alapból kikapcsolva.

**F4 — Dokumentum és gráf (kapu: G5):** Document Bridge (forgatókönyv, shotlista, SRT/VTT/ASS, EDL/OTIO, PDF/DOCX), tudásgráf PostgreSQL-táblákban, összetett lekérdezés (`AND/OR/NOT/BEFORE/AFTER/OVERLAPS/WITHIN`), compare/diff.

**F5 — Kiadás (kapu: G6):** CPU/GPU-fallback (AC-10/11), VFR-regresszió, biztonság és homokozó, csomagok (.deb, AppImage, Flatpak, tar.gz), Wayland- és X11-ellenőrzés.

### 4.4 Javasolt szeletelés a PR-okhoz (csak jóváhagyás után)

Egy PR = egy téma, az F0 dokumentum-PR-jai külön, a kód csak G0 után: `MI-F0.x` dokumentumok → `MI-F1.x` migráció + `cfa4-mi` váz → `MI-F1.x` ID/anchor → … Minden commit egy feladatazonosítóval; a nagy PR-ok szétválasztva; a `Cargo.toml`/`Cargo.lock` és az `i18n/*.tsv` közös fájloknál csak a saját sor. CodeRabbit csak ott kell, ahol a coordination §2.9 kockázatosnak mondja (pl. `crates/platform`, kodek-crate, szabályfájl, CI).

## 5. Elfogadás és mérés

- Elfogadási tesztek: AC-01–AC-20 változatlanul (FINAL 2.0 §13). A célszámok (lexikai Recall@10 ≥95%, szemantikus ≥85%, vizuális ≥80%, magyar tiszta WER ≤15%, p95 ≤2 s) **induló célok**; F0.6 mérése után kell megerősíteni vagy módosítani, tulajdonosi jóváhagyással.
- Mérés a referenciagépen (`docs/development/reference-machine.md`), CPU-only futással is. Lejátszás és render képkockaideje nem romolhat az indexelés alatt (a nem Rust komponensekre vonatkozó szabály).
- Minden crash-javítás regressziós teszttel; az új parancsok ellenséges paraméterteszttel; az elemzők mutációs fuzz-teszttel (AGENTS.md §0.8).

## 6. Kockázatok

| Kockázat | Hatás | Kezelés |
|---|---|---|
| Magyar ASR/szemantikus minőség elmarad a célszámtól | AC-02/03 nem teljesül | F0.6 korai mérés; célszám módosítása csak jóváhagyással |
| A 12 GB VRAM / 16 GB RAM alsó határ miatt kevés felhasználó fut AI-t | szűk felhasználói kör | az L0–L1 (metaadat, beszéd, szöveg) CPU-n is működjön; „az AI alsó határ alatt a CFA4 többi része fut” |
| HNSW-index memóriaigénye a 16 GB-os gépen | OOM, lassulás | a keret a `cfa4-tasks` erőforrás-kezelőjén át, részleges (modellenkénti) index |
| Sémabővítés ütközik a DATA-PG projekttel | csúszás | F0.4 egyeztetés, döntés a coordination-logba |
| A MI elviszi az erőforrást a szerkesztéstől | rossz szerkesztési élmény | P2 osztály, szüneteltetés, a UI elsőbbsége |

## 7. Döntési pontok (D1–D8: István 2026-11-24-én az ajánlás szerint elfogadta; D7: a terv marad .md fájl, `docs/plans/`-ba nem kerül; D8: sajtófigyelés nincs a hatókörben)

| ID | Kérdés | Ajánlás |
|---|---|---|
| D1 | Jóváhagyod-e ezt a végrehajtási tervet, és azt, hogy **csak az F0** (dokumentáció és mérés, kód nélkül) induljon el? | Igen: az F0 kockázatmentes, a kód G0 után külön jóváhagyással. |
| D2 | ~~Az F0.1 azonnal induljon~~ **Visszavonva** (István, 2026-11-24): az F0.1 törölve. | – |
| D3 | Az első kiadható szint legyen az **F2** (magyar metaadat-, beszéd- és szövegkeresés + Qt6 panel), a vizuális/hang/OCR csak F3-tól? | Igen, ahogy a FINAL 2.0 §1 is mondja. |
| D4 | Egy új `cfa4-mi` crate belső modulokkal, a 15 külön crate helyett? | Igen; később bontható. |
| D5 | Az első kiadásban egy helyi klaszter és projektizoláció legyen, a tenant-szintű jogosultság a BacklotHub döntéséig maradjon [nyitott]? | Igen. |
| D6 | A modell-licenc szigora: a FINAL 2.0 szerint a súly- és tanítóadat-licenc a felhasználó felelőssége, rögzítve és megjelenítve; elegendő ez az F3 modelljeinél, vagy kérsz tételenkénti jóváhagyást? | Marad a FINAL 2.0 (rögzítés + egyszeri elfogadás); nem kereskedelmi *kód* tételes döntéssel. |
| D7 | Jóváhagyás után a terv kerüljön-e a `docs/plans/` mappába (a coordination §2.11 ezt írja elő, PR-rel), vagy maradjon .md-fájl? | Te döntesz; a §2.11 szerinti áthelyezéshez külön, a te jóváhagyásoddal készülő PR kell. |
| D8 | A „sajtófigyelés/média monitoring” (külső, hír- és sajtóforrások figyelése) hozzátartozik a hatókörhöz? | Nem: a FINAL 2.0 offline-first, a külső forrás ellentmond az „adat nem hagyja el a gépet” elvnek; külön projekt lehet. |

## 8. Következő lépések jóváhagyás után

1. István jóváhagyja (D1–D8): ezzel az F0 indulhat.
2. F0.2–F0.8 a jóváhagyott sorrendben, egy-egy dokumentum-PR-ral a coordination.md szerint („Ready for review”, nem én olvasztom be; a „Gazda:” issue az F0 PR-okkal).
3. **G0 teljesült** (István, 2026-11-25): az F1 indulhat, a hézagrendezési terv szerinti crate-térképpel (R3) és médiaazonosítóval (R1). A **Whisper kiadhatósága (G19) az elejére kerül** (R5). A FINAL 2.0 §14 munkacsomagjai közül először a P0-k (DEV-03, DEV-04, DEV-05, DEV-08) indulnak, egy PR = egy téma.

## 9. Összevetés az eredeti FINAL DRAFT 2.0 szöveggel (István beillesztése, 2026-11-24)

István beillesztette az eredeti, 2026-10-31-i „FINAL DRAFT 2.0 – jóváhagyásra” szöveget, és kérte a teljes anyag újraelemzését. Az összevetés a beillesztett szöveg és a repóbeli `CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md` **kézi, szakaszonkénti olvasásán** alapul (nem gépi diff).

**Eredmény:** a beillesztett szöveg **tartalmilag azonos** a repóbeli FINAL 2.0-val. A célok, az MI-01–18, a DM-01–18, a 15 logikai modul, a séma, a keresési terv, a graph, az F0–F5 fázisok, az AC-01–20 tesztek, a G0–G6 kapuk és a DEV-01–20 munkacsomagok megegyeznek. Az eltérések kizárólag a 2026-11-22-i igazításból (FINAL 2.0 §18) származnak. **Új követelmény vagy új képesség a beillesztett szövegben nincs**, ezért ez a terv nem módosul tartalmában.

| Téma | Beillesztett (2026-10-31) | Repóbeli FINAL 2.0 / ez a terv | Következmény |
|---|---|---|---|
| Médiamotor | „CFA4 FFmpeg 9.0.2” mint elsődleges | saját Rust motor elsődleges, FFmpeg ≥ 9.0.2 és GStreamer kiegészítő a `cfa4-route`-on át | a repóbeli (ADR 0005) az irányadó |
| GPU | „NVIDIA opcionális” | GPU/NPU opcionális és gyártófüggetlen | AGENTS.md vendor neutrality |
| VRAM | „8 GB VRAM-on nem szabad több nagy modellt” | alsó határ 12 GB VRAM / 16 GB RAM, a 8 GB-os profil megszűnt | VISION §5 |
| Objektumdetektor | YOLO-család elsődleges jelölt | Apache/MIT detektor az alap; YOLO (AGPL) csak külön folyamatú, választható worker | licensing.md §3, 2026-11-22 |
| Python-komponensek | PySceneDetect, faster-whisper, WhisperX elsődleges | meglévő `scene_detect` és `cfa4-speech` az alap; külső jelölt csak mért előnnyel | Rust-first |
| Desktop | „KDE Plasma / Wayland” | KDE Plasma, Wayland és X11 | CFA4-QT6-FINISH-001 D3 |
| Csomagok | DEB, Flatpak, AppImage | + tar.gz | releasing.md |
| Idő | „PTS-hez kötött FrameAnchor” | tárolás `cfa4_time::Tick`-ben, a PTS forrásadat | CLAUDE.md (Exact time) |
| Tár | „PostgreSQL + pgvector”, séma `media_intelligence` | PostgreSQL 18, `cfa4` klaszter, `mi` séma (`cfa4-store`) | ADR 0006; DATA-PG 4.5 |
| Qt6-készültség | „kb. 53%, történeti” | nem használjuk számként | `docs/qt-parity.md` az irányadó |

**Amit a beillesztett szövegből szándékosan NEM viszünk át a repóba (AGENTS.md):**
1. **Az upstream márkaneve** (az upstream módosításának tilalma): az upstream márkanév nem szerepelhet a CFA4-ben (AGENTS.md; `python/tests/test_independence.py`). A repóbeli szöveg ezért „az upstream”-et ír. Ez a terv sem használja a nevet.
2. **A Qt6-panel szemléltető képei** (külső stock- és cikk-képek forrásmegjelöléssel): képi elemet csak nyílt licenccel és `.attribution` sidecarral lehet repóba tenni (AGENTS.md §1); a panel vázlatához saját, CFA4-ben generált tartalom kell.
3. **A „CFA3 forrásfájlok” mint szerződésforrás** (a beillesztett 2. pont): István 2026-11-24-i döntése szerint a ChatGPT-eredetű források nem használhatók. A DM-01–18 csak a repóbeli, már jóváhagyott FINAL 2.0 szövegében él tovább.
4. **A „jóváhagyom, véglegesítsd” blokk** és az eredeti beszélgetés állapotsorai: ezek a korábbi beszélgetés részei, a repóbeli FINAL 2.0 jóváhagyása ettől függetlenül érvényes.

**Megerősített elvek a beillesztett szövegből (már benne vannak a tervben):** a `NOT` feltétel csak elemzési lefedettséggel igazolható („nem igazolt” állapot); az LLM nem opcionálisan sem készíthet kontrollálatlan SQL-t; a relevanciapont nem ténybizonyosság; a három külön magyar képesség (lexikai, szemantikus szöveg, keresztmodális) külön igazolandó, egyetlen embeddingmodell nem fedi le mindhármat; a szinkron indexgeneráció-csere és a törlés/visszavonás utáni cache-érvénytelenítés; a Media Intelligence nem helyettesíti a közös Qt6/kodek/telepítési regressziót.

**Következtetés:** a terv egésze három, egymásra épülő dokumentumból áll: (1) a jóváhagyott, repóbeli FINAL 2.0 (mit építünk), (2) ez a végrehajtási terv (mire építünk, milyen sorrendben, milyen döntésekkel), (3) az F0 kimenetei (mérések, leltár, sémajavaslat). Külön, negyedik „összevont” terv nem készül, mert csak a FINAL 2.0 másolata lenne.

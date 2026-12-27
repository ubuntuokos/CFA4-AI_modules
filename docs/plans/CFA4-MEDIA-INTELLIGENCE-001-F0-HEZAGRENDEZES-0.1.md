# CFA4-MEDIA-INTELLIGENCE-001 — Hézagrendezési terv 1.0 (F0.3 + F0.4, VÉGLEGES, JÓVÁHAGYVA 2026-11-25)

> **Kanonikus példány: [CFA4-Plans `CFA4-editor/docs/plans/CFA4-MEDIA-INTELLIGENCE-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-MEDIA-INTELLIGENCE-001.md); ez a másolat nem érvényes** (az összevont projekt-tervfájl fejezete lett; István, 2026-12-19, CFA4-PLANS-DUPLIKACIO-001 10. fejezet). A szöveg alatta változatlan.


**Státusz:** **VÉGLEGES.** István 2026-11-25-én jóváhagyta a módosítások rögzítése után, és a fejlesztés kezdését engedélyezte. **Nem PR, nem kerül a repóba** (István szabálya: tervek .md-ben, jóváhagyásra). Fejlesztés nem indul.
**Készült:** 2026-11-25, a `main` fe96750a állapotán, csak olvasással.
**Alap:** [F0.2 leltár](CFA4-MEDIA-INTELLIGENCE-001-F0-2-KOMPONENSLELTAR-0.1.md) L1–L8 hézagai; [végrehajtási terv](CFA4-MEDIA-INTELLIGENCE-001-VEGREHAJTASI-TERV-0.1.md); FINAL 2.0 és DATA-PG 4.5 (`docs/plans/`).
**Cél:** mind a nyolc hézagra egyértelmű **döntési javaslat** (ajánlott változat + indok + ki dönt), a crate-térkép (F0.3) és a `mi` sémabővítés (F0.4). Ami másik projektet érint, azt a coordination §2.8 szerint a tulajdonossal és a gazdával kell eldönteni; ezt külön jelzem.

## 1. A hézagok rendezése egy oldalon

| # | Hézag | Javasolt rendezés | Ki dönt | Érint másik projektet? |
|---|---|---|---|---|
| L1 | `mi` séma, pgvector, `cfa4_owner_mi`, `kind = index` hiányzik | F1: egy `mi` migráció a `cfa4-store`-ban + `index` feladatfajta a `cfa4-tasks`-ban (3. pont) | István (jóváhagyás) | DATA-PG, TASKSTORE (egyeztetés) |
| L2 | Gyenge média-azonosító, nincs `project_id` | **B változat (elfogadva 2026-11-25):** mintavételes SHA-256 (`sha256s1`), teljes hash opcionálisan később; projekt: út + opcionális `project_id` (2. pont) | **István** | **Igen:** `.fcproj` séma, DATA-PG |
| L3 | Magyar WER és Recall@K nincs mérve | F0.6: korpusz- és mérési terv, nyílt licencű korpuszok ellenőrzése (4. pont) | István (korpuszválasztás) | Nem |
| L4 | Keresés csak kifejezés-egyezés | **(elfogadva 2026-11-25)** PostgreSQL `simple` + `unaccent` + `pg_trgm`; ragozás F0.7-ben mérve (5. pont) | István | Nem |
| L5 | Homokozó nem alkalmazott | F1/F2 nem függ tőle; **G4 (F3) előfeltétele a SECURITY-001 B3** (6. pont) | István | SECURITY-001 (ütemezés) |
| L6 | Beágyazó/OCR/hangmodell nincs az `ai.model`-ben | F0.5 modelljelölt-táblázat; bejegyzés csak a felhasználói elfogadáskor (7. pont) | István | AI_modules ADR 0008 |
| L7 | Jelenetdetektor csak szerkesztési művelet | `cfa4-mi` adapter a `cfa4_render::scene`-re, a render crate módosítása nélkül (3. pont) | – | Nem |
| L8 | Whisper kiadásokban ki van kapcsolva (G19) | **Elfogadva 2026-11-25: a Whisper az ütemterv elején kapcsolhatóvá válik** (a G19 előre hozva, 8. pont) | István | Kiadási terv |

## 2. L2 — médiaazonosság és projektazonosító (a fő döntés)

**Mi a probléma.** A `.fcproj` ma `MediaIdentity { size, fingerprint: u64 }`-t őriz (méret + az első és az utolsó MiB 64 bites hash-e; `crates/project/src/lib.rs`). Ez relinkeléshez elég, de a `mi.asset` (DATA-PG 4.5) `UNIQUE(hash_alg, content_hash)` kulcsot kér, és az 64 bitnél ütközhet: azonos méretű, azonos elejű és végű, de más közepű fájlok (például részlegesen módosított felvételek) azonosnak látszanának. Az index így rossz médiához rendelhetné az átiratot és a vektorokat. `project_id`-t a `project` crate-ben nem találtam.

**Változatok:**

| | A: teljes fájl SHA-256 | **B: mintavételes SHA-256 (ajánlott)** | C: a meglévő 64 bit |
|---|---|---|---|
| Azonosság | gyakorlatilag ütközésmentes | gyakorlatilag ütközésmentes valódi médiára (méret + több szétszórt 1 MiB-os blokk), de nem bizonyítja a teljes egyezést | ütközhet |
| Költség | a teljes fájl olvasása (nagy forrásanyagnál órák) | néhány MiB olvasás fájlonként, másodperc alatt | már megvan |
| Kulcs a `mi.asset`-ben | `hash_alg = 'sha256'` | `hash_alg = 'sha256s1'` (a séma `hash_alg` oszlopa ezt már megengedi) | nem elég egyedi kulcsnak |
| Később bővíthető | – | igen: teljes hash opcionális, új `hash_alg`-gal, egyező sor frissítve | – |

**Javaslat (B):**
1. A **mintavételes SHA-256** a méretből és meghatározott blokkokból képzett kivonat (például az első, az utolsó és legfeljebb 14 egyenletesen elosztott 1 MiB; a pontos mintavételi szabályt az F0.4 rögzíti és verziózza `s1` néven). Az `sha2` a workspace-ben már függőség, GPL-kompatibilis (MIT OR Apache-2.0).
2. A kivonatot a **háttérindexelő** számolja (P2, szüneteltethető, nem blokkolja a szerkesztést), nem import közben; addig az asset `index_state = 'pending_hash'`, és a `MediaIdentity` marad a relinkelés kulcsa.
3. A **teljes fájlos hash opcionális** későbbi bővítés (`hash_alg = 'sha256'`), felhasználói kérésre vagy duplikáció-ellenőrzésnél (AC-17); a `mi` mindkettőt egyazon `asset` alá fűzi.
4. **A `MediaIdentity` nem változik**, ezért a `.fcproj` formátuma sem; ez elkerüli a projektfájl-séma módosítását.

**Projektazonosító (`project_id`):**
- **Változatok:** (a) új `project_id` mező a `.fcproj`-ban (sémaemelés, a `project` crate és a projektformátum tulajdonosával egyeztetve), (b) csak a projektfájl elérési útja (`mi.project_link.project_path`), (c) kettő együtt: út most, `project_id` később.
- **Javaslat (c):** az F1 az **elérési útra és a médiaelem-hivatkozásra** (`media_item_ref`) épül, ahogy a DATA-PG 4.5 `mi.project_link` táblája már előírja, a `project_id` oszlop **nullable**. A stabil azonosító bevezetése külön, a projektformátumot érintő döntés (a `docs/project-files.md` és a `project` crate gazdája), amelyet a tulajdonos és a gazda együtt hoz meg (coordination §2.8); az MI-nek nem kell rá várnia.
- **Következmény:** a projekt áthelyezésekor (átnevezés, másolás) a `project_link` elavulhat, az újraépítés a `.fcproj` olvasásából helyreállítja (a `mi` származtatott adat).

## 3. F0.3 — crate-térkép (rétegek szerint)

**Tény:** az L5 `cfa4-store`-t a motor (L4) nem érheti el; a repóban egyedül az `apps/cfa4-cli` (L6) függ tőle, a feladatsor pedig a `cfa4-tasks` (L2) `TaskBackend` trait-jén át használja (`crates/store/src/backend.rs`). Ugyanezt a **függőség-megfordítást** követjük az MI-nél, így a `cargo xtask layers` szabályai sértetlenek.

| Elem | Hely / réteg | Tartalom |
|---|---|---|
| `cfa4-mi` (új, **L2**) | `crates/mi` | tiszta logika, DB nélkül: azonosítók (`MediaId`, `SegmentId`, `EvidenceId`…), időhorgony `Tick`-ben, provenance-osztályok, strukturált lekérdezéstervező (`AND/OR/NOT/BEFORE/AFTER/OVERLAPS/WITHIN`), keresési trait-ek (`SearchBackend`, `IndexSink`), `NOT` = „nem igazolt” szabály, `SceneDetector`/`Transcriber` adapterek. Csak alacsonyabb rétegtől függ (`time`, `project`, `speech`, `render::scene`). |
| `cfa4-store` `mi` modul (**L5**) | `crates/store/src/mi/` | SQL: migráció, `mi` séma, pgvector-kezelés, `cfa4-mi` trait-ek implementálása, modellenkénti HNSW-index `SET ROLE cfa4_owner_mi`-vel (DATA-PG D-6) |
| Motorparancsok (**L4**) | `crates/engine` | `mi.search`, `mi.index`, `mi.status`, … a trait-eken át, DB nélkül tesztelhető `MemoryIndex`-szel (mint a `MemoryTaskStore`) |
| Összekötés (**L6**) | `apps/cfa4-cli` (`serve`) | a store-implementáció beinjektálása a motorba |
| Qt6 panel | `python/cfa4_qt/panels/` | `mi_search.py` dokkolható panel, csak motorparancsokat hív, minden widgetnek automatizálási azonosító |
| `index` feladatfajta | `crates/tasks` | P2 osztály, kérésre P1, ellenőrzőpont a `tasks` sémában |

**Miért egy crate a 15 helyett:** a FINAL 2.0 §4 szerint a 15 modul felelősségi felosztás, nem crate-lista; a meglévő crate-ek (`speech`, `objtrack`, `tasks`, `store`, `route`, `sandbox`) a felelősségek nagy részét lefedik. A `cfa4-mi` belső moduljai (`ids`, `anchor`, `query`, `provenance`, `evidence`, `revision`, `graph`) később külön crate-be bonthatók, ha a rétegszabály vagy a fordítási idő kéri.

**L7 (jelenet):** a `cfa4_render::scene::SceneDetector` (L3) a nyers médiára is hívható, mert a jelet kockánként számolja (`Signature`, `detect_cuts`). A `cfa4-mi` adapter ebből `mi.segment (kind='shot')` sorokat ad; a render crate nem módosul, a szerkesztési parancs (`clip.sceneEditDetection`) változatlan.

## 4. L3 — magyar benchmark (F0.6 terv)

**Cél:** a FINAL 2.0 §13 induló célszámainak (WER ≤ 15%, lexikai Recall@10 ≥ 95%, szemantikus ≥ 85%, vizuális ≥ 80%, p95 ≤ 2 s) első mérése a referenciagépen, CPU-only módban is.

| Adathalmaz | Cél | Forrás (ellenőrizendő) |
|---|---|---|
| H1: magyar tiszta beszéd + dialógus | ASR WER | nyílt licencű magyar beszédkorpuszok (jelöltek: Common Voice magyar, FLEURS magyar); **a licencet és a letöltési feltételeket az F0.5-ben kell ellenőrizni, mielőtt bármi a repóba vagy a mérésbe kerül** |
| H2: magyar lekérdezés → idegen nyelvű szöveg | szemantikus Recall@10 | saját összeállítású lekérdezés–szöveg párok, emberileg ellenőrizve |
| H3: kép/jelenet/mozgás | vizuális Recall@10 | saját, CFA4-ben generált vagy nyílt licencű felvételek (AGENTS.md §1: asset-szabály) |
| H4: hangesemény + időbeli feltétel | hangkeresés, AC-06 | saját generált/nyílt licencű hang |

**Szabályok:** a tanító-, modellválasztó és végső tesztadat külön; a korpuszt a repóba nem commitoljuk (AGENTS.md: nagy bináris fixture nem kerül a repóba, pinelt commit + sha256 a letöltéshez); a méréseket a referenciagépen végezzük (`docs/development/reference-machine.md`); ami fizikai tesztet kihagyunk, felvesszük a `docs/development/deferred-physical-tests.md`-be (coordination §2.14). Az első mérési eredmény nélkül a célszámok nem „kapuk”, csak célok.

## 5. L4 — magyar lexikai réteg

**Javaslat:** első körben PostgreSQL-beépített eszközökkel, külső NLP nélkül:
1. `tsvector` `simple` konfiggal (TASKSTORE §4: nyelvfüggetlen, mert egy film több nyelvet is kever);
2. `unaccent` a kisbetűs, ékezet nélküli egyezéshez (AC-01 ékezet nélküli alak);
3. `pg_trgm` háromjegyű (trigram) hasonlóság a ragozott és elütéses alakokhoz;
4. **ragozás (szótövezés):** az F0.7-ben három változat mérendő a H1/H2 korpuszon: (i) csak trigram, (ii) magyar szótár alapú tövezés (a Hunspell magyar szótár licencét előbb ellenőrizni kell, GPL-kompatibilitás: AGENTS.md), (iii) szinonimaszótár a filmes szakszavakra (felhasználói és beépített).
**Ellenőrizendő:** hogy az Ubuntu PostgreSQL 18 csomagjaiban az `unaccent` és `pg_trgm` bővítmény elérhető-e a `cfa4` klaszterben (ugyanaz a rendszercsomag-elv, mint a pgvectornál; hiány esetén kezelhető hibát adjon, a többi funkció működjön).
**Nem cél:** LLM-alapú lekérdezésfordítás (FINAL 2.0 §7: nincs kontrollálatlan SQL).

## 6. L5 — homokozó-függőség ütemezése

| Fázis | Függ a homokozótól? | Indok |
|---|---|---|
| F1 (azonosító, metaadat, API) | nem | nincs modellfuttatás |
| F2 (magyar ASR, jelenet, panel) | nem | az ASR és a jelenetdetektor ma a motor folyamatában fut, már létező, ellenőrzött Rust-kódként (`cfa4-speech`, `render::scene`); új, nem megbízható kód nem kerül be |
| **F3 (külső modellworkerek: beágyazás, OCR, detektor)** | **igen** | külön folyamatú, letöltött modellformátumot futtató workerek csak akkor, ha a `cfa4-sandbox` alkalmazása (SECURITY-001 B3 motor, B4 médiahost) és a pickle nélküli formátumszabály él |

**Javaslat:** a G4 (F3 kapu) kiegészül egy előfeltétellel: „a SECURITY-001 B3 kész, a worker profilja (`cfa4-sandbox`) alkalmazva”. Ha addig az F3 elé ér az ütemterv, a vizuális/hang-index a worker nélküli, saját Rust-úton marad (pl. csak a már meglévő képességek), vagy vár. Az ütemezés a SECURITY-001 projekt dolga, az MI csak függőségként jelzi (coordination §2.8).

## 7. L6 — modellnyilvántartás

- Az `ai.model` az **egyetlen** modellnyilvántartás (D-7); az MI nem készít sajátot.
- F0.5 egy **jelölttáblát** állít össze minden F3-modellre: család, revízió, `sha256`, forrás, és a **négy licencmező** (`code`, `dependencies`, `weights`, `dataset`), a felhasználó letöltési és egyszeri elfogadási lépésével. Bejegyzés a nyilvántartásba **csak** letöltéskor és elfogadáskor történik (a CFA4 modellt nem szállít, automatikus licencfeltételezés tilos).
- Nem kereskedelmi *kód* csak külön worker lehet, tételes tulajdonosi döntéssel; AGPL-es kód (pl. YOLO) csak opcionális, külön folyamatú worker (licensing.md §3).

## 8. L8 — Whisper a kiadásokban

A G19 szerint a `whisper` feature a kiadásokban ki van kapcsolva (becslés: 5–10 óra a modelletöltési UX és a licencellenőrzés). Mivel az **F2 első kiadható szintje az átirat-index**, a G19 az F2 kiadhatóságának **kapcsolt feltétele**: nélküle csak a metaadat- és importált feliratkeresés (L0) adható ki. Javaslat: az F2 kapu (G2/G3) része, hogy a beszédfelismerés a kiadásban kapcsolható, a modell a felhasználói letöltéssel és elfogadással kerül a gépre. A G19 megoldása a Transcript-projekt dolga; az MI csak hivatkozik rá. **István 2026-11-25-i döntése: a Whisper az elején mehet**, azaz a G19 az ütemterv elejére kerül (nem az F2 kapujára vár).

## 9. F0.4 — a `mi` séma bővítése (javaslat a DATA-PG-vel egyeztetve)

A DATA-PG 4.5 táblái (`mi.asset`, `mi.project_link`, `mi.segment`, `mi.transcript`, `mi.tag`, `mi.embedding_model`, `mi.embedding`, `mi.face_consent`) **változatlanok**. Az alábbiak a FINAL 2.0 §6 csoportjaiból hiányzó, **újabb fázisokban** szükséges bővítések; mind nullable-barát és migrációnként külön:

| Tábla | Fázis | Mire | Megjegyzés |
|---|---|---|---|
| `mi.asset` (módosítás) | F1 | `hash_alg` értékei: `sha256s1`, később `sha256`; `index_state` kiegészül `pending_hash`-sel | a 2. pont szerint; nincs sémaváltás, csak értékkészlet |
| `mi.evidence` | F1 | minden gépi találat bizonyítéka: `segment_id`, `kind`, `model_id`, `confidence`, `provenance_class`, `review_state` | AC-08; a provenance-osztályok a FINAL 2.0 §11 szerint |
| `mi.index_generation` | F1 | tranzakcióbiztos generációcsere | AC-09; a régi generáció addig él, amíg az új teljes |
| `mi.revision` + `mi.change_event` + `mi.tombstone` | F1–F2 | változáskövetés, törlés és hozzáférés-visszavonás utáni érvénytelenítés | DM-09, DM-12 |
| `mi.job_checkpoint` | F1 | az `index` feladat ellenőrzőpontja | a `tasks` sémát nem érinti (egy séma, egy migrációs tulajdonos) |
| `mi.collection` + `mi.collection_item`, `mi.saved_query`, `mi.feedback` | F2 | gyűjtemények, mentett lekérdezések | DM-16, DM-17 |
| `mi.audio_event`, `mi.ocr_text`, `mi.object_track` | F3 | hang, OCR, objektum | modellfüggő |
| `mi.document`, `mi.document_anchor`, `mi.asset_link` | F4 | Document Bridge | első körben csak kapcsolattáblák |
| `mi.graph_node`, `mi.graph_edge` | F4 | tudásgráf PostgreSQL-ben | külön gráfmotor nem |

**Szabályok (változatlanok):** a `mi` tisztán származtatott adat, eltérésnél a `.fcproj` nyer (P9); minden időpont `cfa4_time::Tick` egész szám; a sémát és a migrációt a `cfa4-store` birtokolja; indexépítés csak `tasks` feladatként a `cfa4_owner_mi` szereppel; arcbeágyazás csak a `mi.face_consent` bekapcsolása után. A tényleges oszlopokat, kulcsokat és ellenőrző feltételeket az F1 migrációs terve írja le; ez a tábla csak a hatókört rögzíti.

## 10. Mit kell Istvánnak eldöntenie

| ID | Kérdés | Ajánlás |
|---|---|---|
| R1 | A médiaazonosság legyen a **B változat** (mintavételes SHA-256, `sha256s1`, a `MediaIdentity` és a `.fcproj` változatlan)? | Igen. **ELFOGADVA (István, 2026-11-25).** |
| R2 | A `project_id` nélkül induljunk (út + `media_item_ref`, `project_id` nullable), a stabil azonosító külön, a projektformátumot érintő döntés legyen? | Igen. **ELFOGADVA** (a terv jóváhagyásával, 2026-11-25). |
| R3 | A crate-szerkezet: egy új tiszta `cfa4-mi` (L2), `mi` modul a `cfa4-store`-ban, parancsok a motorban, összekötés a `cfa4-cli`-ben? | Igen. **ELFOGADVA** (a terv jóváhagyásával, 2026-11-25). |
| R4 | Az F3 előfeltétele a SECURITY-001 B3 (G4 kapu kiegészítése)? | Igen. **ELFOGADVA** (a terv jóváhagyásával, 2026-11-25). |
| R5 | Az F2 kiadhatósága kapcsolt feltétele a G19-nek (Whisper kapcsolható a kiadásban)? | Igen. **ELFOGADVA, szigorítva (István, 2026-11-25): „Whisper mehet az elején”.** A Whisper kiadásban való kapcsolhatósága (G19) az ütemterv **elejére** kerül, nem az F2 kapujára vár: az F0/F1 mellett, párhuzamosan indul. A G19 a Transcript-projekt feladata; az indítás előtt a gazdának és a tulajdonosnak jelezni kell (coordination §2.8), az MI nem veszi át. |
| R6 | A magyar lexikai réteg első köre `simple` + `unaccent` + `pg_trgm`, a ragozás F0.7-ben mérve? | Igen.**ELFOGADVA (István, 2026-11-25, L4).** |
| R7 | A benchmark-korpuszok csak az F0.5-ben ellenőrzött nyílt licenccel kerülhetnek mérésbe, a repóba nem? | Igen. **ELFOGADVA** (a terv jóváhagyásával, 2026-11-25). |

## 10a. Rögzített döntések (végleges)

| ID | Döntés | Forrás |
|---|---|---|
| R1 | Médiaazonosság: mintavételes SHA-256 (`sha256s1`); a `MediaIdentity` és a `.fcproj` változatlan | István, 2026-11-25 (üzenet) |
| R2 | `project_id` nélkül indulunk; `project_link` út + `media_item_ref`; a stabil azonosító külön, projektformátumot érintő döntés | a terv jóváhagyása, 2026-11-25 |
| R3 | `cfa4-mi` (L2, tiszta) + `mi` modul a `cfa4-store`-ban + motorparancsok + összekötés a `cfa4-cli`-ben | a terv jóváhagyása |
| R4 | Az F3 (G4) előfeltétele a SECURITY-001 B3 | a terv jóváhagyása |
| R5 | A **Whisper az ütemterv elején megy**: a G19 előre kerül, nem vár az F2 kapujára | István, 2026-11-25 („Whisper mehet az elején”) |
| R6 | Magyar lexikai réteg: `simple` + `unaccent` + `pg_trgm`, a ragozás F0.7-ben mérve | István, 2026-11-25 (L4 elfogadva) |
| R7 | Benchmark-korpusz csak ellenőrzött nyílt licenccel, a repóba nem | a terv jóváhagyása |
| – | **A fejlesztés kezdhető** (F1); a másik projektet érintő pontok (`project_id`, SECURITY-001 B3, G19) jelzése a gazdának a koordinátoron át | István, 2026-11-25 |

## 11. Következő lépések jóváhagyás után

1. Átvezetem a döntéseket a végrehajtási tervbe (F0.3/F0.4 kész, R1–R7 rögzítve).
2. F0.5 (modell- és korpuszlicenc-táblázat), F0.6 (benchmark-terv részletei), F0.7 (magyar lexikai réteg mérési terve), F0.8 (fizikai tesztek tervezése): mind .md-ben, jóváhagyásra.
3. A másik projektet érintő pontokat (`project_id`, SECURITY-001 B3, G19) a coordination §2.8 szerint a gazdának és a tulajdonosnak jelzem; ezt **csak a te jóváhagyásod után**, és csak a megfelelő csatornán.
4. Az F1 csak az F0 záró (G0) jóváhagyása után indulhat.

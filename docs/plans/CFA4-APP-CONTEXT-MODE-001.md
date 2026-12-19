# CFA4-APP-CONTEXT-MODE-001 – projektfájl (egy projekt, egy tervfájl; R1.14b)

**Elsőbbség (CFA4-PLANS-DUPLIKACIO-001, 10. fejezet 2.7, István jóváhagyta 2026-12-19):** ahol a fejezetek eltérnek, a **2. fejezet (1.1-FINAL, 2026-12-13)** érvényes; az 1. fejezet 69. sora ezzel felülírt (a megvalósítás helye a CFA4-AI_modules). A C1 nem indul, amíg a SYNC-1 be nem olvadt (D-C). A fejezetek szövege változatlan, csak a fájl lett egy.

**Fejezetek:**
1. 1.0 (VÉGLEGES, 2026-11-28)
2. 1.1-FINAL: a megvalósítás helye (2026-12-13)
3. DATA-PG-JAVASLAT (C0)

**Hivatkozás az editorból:** a CFA4-editor 1.0 és DATA-PG fájlja helyén rövid hivatkozó fájl áll erre a fájlra (az editor szál végzi).

---

# 1. fejezet – 1.0 (korábbi fájl: `CFA4-APP-CONTEXT-MODE-001.md`)

# CFA4-APP-CONTEXT-MODE-001 – Context Mode-szerű képesség a CFA4 alkalmazásban (ellenőrzés és javított terv), VÉGLEGES 1.0

> **Állapot:** VÉGLEGES 1.0, jóváhagyta István (ubuntuokos) 2026-11-28-án (D1–D9 az ajánlás szerint; a „véglegesítsd, és utána kezdheted a fejlesztést” utasítással). Ez a szöveg a 0.3 változata; a 0.1–0.3 a munkamenet előzménye, a repóban ez a fájl az irányadó (`docs/coordination.md` §2.11).
> **Dátum:** 2026-11-28 · **Kérte:** István (ubuntuokos) · **Előzmény:** `CFA4-APP-CONTEXT-MODE-001-0.1.md`
> **Hatókör:** a CFA4 **mint termék** (Qt6 UI, Rust-motor, helyi MI, helyi PostgreSQL). A fejlesztési folyamatra (agentek, CI) ez nem vonatkozik.
> **Ellenőrzött állapot:** `CinemaFundArchitecture4` main `4e6f9b0b` (2026-11-28), `CFA4-AI_modules` main `e2746cb` (2026-11-16), `CFA4-sdk` main `548b84c` (2026-11-11). Donor: `mksglu/context-mode`, main, `package.json` 2.2.4.
> **Engedélyezett fejlesztés (István, 2026-11-28):** a **C0** (ADR, mérések, DATA-PG-javaslat) azonnal indul. A **C1** csak akkor indulhat, ha a C0 mérése igazolja a hasznát (D1). A C1b, C2–C5 a §8 belépési feltételeihez kötött; a C2 ezen felül a D9 szerinti gazda–tulajdonos döntésre vár (`docs/coordination.md` §2.8). Terv-módosítás megállítja a munkát (§2.10).
> **D7 lezárva:** a terv a repóba kerül (`docs/plans/`), a C0 első PR-jával; a PR a tulajdonos kifejezett utasításán alapul.

## 0. Mi változott a 0.2-höz képest (a két terv teljes elolvasása után)

A 0.2 e két tervet csak részben olvasta. A teljes szöveg alapján:

| # | 0.2 | 0.3 |
|---|---|---|
| 1 | „Prompt-injection szabály sehol nincs” | **Téves.** A MI FINAL 2.0 §11 előírja a „prompt injectionnek ellenálló dokumentumfeldolgozást”, a §7 pedig tiltja, hogy az LLM közvetlen SQL-t állítson elő, és hogy a keresés kötelező LLM-től függjön. Ezek a MI-dokumentumokra vonatkoznak, **az MCP/asszisztens felé visszaadott tartalomra nem**; ezt a rést a ctx-nek kell lezárnia (§6, K7) |
| 2 | A `ctx` séma „származtatott, újraépíthető jellegű adat”, ezért kimarad a mentésből | **Téves indok.** A DATA-PG R7/P9/D-14 „származtatott” = a `.fcproj`-ból vagy modellfuttatással újraépíthető (`mi`, `cache`). A `ctx` **elsődleges, nem újraépíthető** előzmény, megőrzési idővel. A mentésből kihagyás továbbra is javasolt, de **tudatos eltérés a D-14 mintától**, tartalmi titkosság miatt (§6, D9) |
| 3 | Az új sémához csak szerep és migráció kell | **Hiányos.** A DATA-PG-t módosítani kell (§4.2 sématérkép, §4.1 szerepek, §5.6 mentés), mert „minden sémának egy migrációs eszköze van”, és az átfedést a `coordination.md` §2.8 szerint a tulajdonossal és a gazdával kell eldönteni (§5, K14, D9) |
| 4 | `CREATE EXTENSION` az alkalmazásszerepből (trusted) | **Pontosítva.** A DATA-PG §5.2 6. lépése szerint a kiterjesztést a `cfa4-db-setup` hozza létre (superuser), nem az alkalmazás. Ez a ctx kiterjesztéseire is így legyen (§4.3) |
| 5 | A magyar keresés minőségét a C0-ban mérjük | **Pontosítva.** A magyar keresési minőség a MI F0/DEV-17 (magyar benchmark) feladata. A ctx nem mér külön magyar benchmarkot, hanem a MI döntését veszi át; addig `simple` + `pg_trgm` (§7) |
| 6 | A `ctx` keresése saját megoldás | **Szűkítve.** A MI `cfa4-mi-search` modulja a közös keresés felelőse („ahol meglévő crate lefedi, nem készül új”). A ctx csak a saját naplójában keres, nem ad általános keresőmotort (§4.3) |
| 7 | A DATA-PG „kiindulási állapota” aktuális | **Elavult a main-hez képest.** A DATA-PG (2026-11-15) szerint a `tasks` sémában csak 3 tábla van és nincs `ai`/`cache`/`mirror`; a main (`4e6f9b0b`) már tartalmazza az `ai`, `cache` sémát, a `tasks.schedule/checkpoint/estimate/run_history/session_task` táblákat és a `SessionMirror`-t. A ctx migrációja ezek után sorakozik, de az ID-k még `text`-ek (D-5 a `uuid` átállást külön lépésben ígéri), ezért a ctx a hivatkozott task-ID-t **szövegként** tárolja, amíg a D-5 le nem fut (§4.3) |
| 8 | DB-kiesés kezelése nincs | **Hozzáadva.** DATA-PG §5.8: futás közbeni kiesésnél a feladatsor nem költözik át memóriába (kétszeri indítás kockázata). A ctx-nél ez a kockázat nincs, ezért a ctx a kiesés alatt memóriába ír, eldob és számol (a `SessionMirror` mintája), és visszatéréskor nem pótol (§4.3) |

## 1. Eredmény röviden

1. **A 0.1 iránya helyes, de három fontos dolgot félreért.**
   - **(a)** A donor megtakarításának nagy része a **kódfuttató homokozóból** (`ctx_execute`) és a hook-átirányításból jön, nem a keresésből. A 0.1 ezeket kizárja, ezért a donor 99,4 %-át nálunk nem szabad elvárni. A kereső-jellegű kategória a donor saját mérésében 77,2 % (3 sor). Helyette a CFA4-ben **típusos, szerver oldali vetítés és lapozás** a megfelelő megoldás (§4.2).
   - **(b)** A 0.1 az A) képességet (kimenet-költségvetés) a PostgreSQL-hez és az MI-asszisztenshez köti. **Nem kell hozzá egyik sem.** Az `automation` crate-ben, memóriában megvalósítható, és már ma segít bármely külső agentnek (Claude Code, Codex stb.), amely a `cfa4-cli mcp`-t használja (§4.1). Ez a terv legnagyobb javítása: az A) lesz az első és önálló lépés.
   - **(c)** A 0.1 több helyen nem létező vagy más repóban lévő dolgokra hivatkozik (lásd §2): nincs asszisztens-terv „prompt-injection szabállyal”, az „ADR 0008” kétféle volt (2026-12-14 óta az audit-ADR az ADR 0018), a `cache` séma nem alkalmas az eredeti kimenetek tárolására (LRU-val törli őket).
2. **Licenc (változatlan, ellenőrizve):** a donor **Elastic License 2.0** (`LICENSE` és `package.json`: `"license": "Elastic-2.0"`). Nem GPL-3.0-or-later-kompatibilis, kód nem kerülhet be és függőség sem lehet. Csak az elvek, saját tiszta Rust-megvalósítással (clean-room: a donor forrását a megvalósításhoz nem olvassuk). Ez a repo-szabályok szerinti értékelés, nem jogi tanács.
3. **Javasolt keret (0.2):** három, külön engedélyezhető réteg, **fordított sorrendben a 0.1-hez képest**:
   - **C1 – Kimenet-költségvetés** az MCP-oldalon, adatbázis nélkül (előfeltétel nincs).
   - **C2 – Tartós, kereshető munkanapló** a meglévő `EventLog`, `jobs` és `tasks.session_task` kiterjesztéseként, PostgreSQL-ben, memória-tartalékkal.
   - **C4 – Ellenőrzőpont/folytatás** csak akkor, ha az asszisztens (E3), az ügynöki szerkesztési terv (E1) és a helyi LLM (AI F6) megvan. Ma egyik sincs kész.
4. **Nem javasolt:** kódfuttatás (`ctx_execute`), hook-alapú blokkolás, felhős Gateway, automatikus önfrissítés, külön „Munkanapló” panel (a meglévő Események panel bővíthető).

## 2. A 0.1 állításainak ellenőrzése a kódon

Jelölés: ✔ igaz · ✘ téves · ◐ részben igaz / pontosítandó · ＋ hiányzik a 0.1-ből.

| # | 0.1 állítás | Eredmény | Bizonyíték (fájl) |
|---|---|---|---|
| 1 | A donor licence ELv2, tiltja a hosztolt szolgáltatást és a licenckulcs megkerülését | ✔ | donor `LICENSE` („may not provide the software to third parties as a hosted or managed service”, „may not move, change, disable, or circumvent the license key…”); `package.json` |
| 2 | A donorhoz Node ≥ 24.15 kell | ✔ | donor `package.json` `engines.node >=24.15.0` |
| 3 | A donor verziója a README és a `package.json` között eltér | ◐ | `package.json`: 2.2.4. A README mérései 2.0.0-next.23/26 verzióra szólnak. Nem ellentmondás: a mérések régebbi buildből vannak |
| 4 | A „99,4 % medián” a donor saját mérése | ✔, de **félrevezető a mi esetünkre** | README: a 36 sorból 19 sandbox (99,5 %), 7 hook-átirányítás (99,8 %), **3 keresés (77,2 %)**, 2 batch (93,1 %). A sorok coding-agent kimenetek (git log, vitest, docker logs), nem szerkesztői projekt-JSON |
| 5 | Resume-blokk ≤ 2 KiB | ✔ | README: „a snapshot of at most 2,048 B”, a mért blokk 2 019 B |
| 6 | `crates/store` létezik, PostgreSQL 18, csak Unix-socket, `cfa4-db-setup`, `cfa4map` | ✔ | `crates/store/README.md`; `crates/store/src/setup.rs` |
| 7 | „Szerver nélkül a szerkesztés nem függ tőle”, `Memory…Backend` mint tartalék | ✔ | `crates/store/src/backend.rs` (`MemoryTaskStore`, ugyanaz a szerződésteszt) |
| 8 | `cfa4-ctx` L2 lehet, mint a `cfa4-mi` | ✔ | `docs/architecture.md` §1: `mi` L2, tiszta logika; `crates/mi/README.md`: a séma a `cfa4-store`-ban lesz, a motor trait-en át éri el |
| 9 | A PG-oldal L5-ben, a ctx-parancsok L4-ben (`crates/engine`) | ◐ | Igaz, de **a motor (L4) nem függhet a `cfa4-store`-tól** (L5). Egyedül az `apps/cfa4-cli` (L6) függ tőle, és ott köti be: `main.rs:627–630` `SessionMirror` → `s.tasks.set_journal(Box::new(mirror))`. A ctx-nek is ezt a fordított függőséget kell követnie (trait az L2-ben, motor tartja a `Box<dyn …>`-t, a CLI köti be). Ráadásul **csak a `serve` módban** van kötés; a `cfa4-cli mcp` ma nem hoz létre store-t |
| 10 | Az MCP a `cfa4-cli mcp` | ◐ | A szerver a `crates/automation` (L5, `rmcp`, stdio); a `cfa4-cli mcp` csak indítja. A kimenet-költségvetés helye ez az L5 crate (§4.1) |
| 11 | Az eredeti kimenet a `cache` sémában (SHA-256 tartalomcím), „sosem törlődik, mert nagy” | **✘** | `cache.entry` célja a renderelt/előnézeti köztes tartalom: `tier IN ('preview','final')`, `key ≤ 256`, és `CacheIndex::evict_to` **LRU-val törli** a legrégebben használtakat (`crates/store/src/cache.rs`, `migrate.rs:240–253`). Nem alkalmas „sosem törlődő” szövegekre. Külön tároló kell (§4.4) |
| 12 | `ai.job`, `tasks.run_history` meglévő, azt használja | ✔ | `migrate.rs:127, 188`; `store/README.md` |
| 13 | „ADR 0008 jobtár / Előnézet–Alkalmazás” | ◐ | **Két különböző ADR 0008 volt; 2026-12-14 óta nincs ütközés.** CFA4 `docs/adr/ADR-0018-cfa4-audit.md` (korábban ADR 0008) = közös auditnapló. A CFA4-AI_modules `docs/adr/ADR-0008-ai-processing-layer.md` = az AI-réteg (Elemzés → Javaslat → Előnézet → Alkalmazás, projektverzió-ellenőrzés). A 0.1 a kettőt összekeveri, a végleges szövegben mindig a repó és a szám együtt szerepel |
| 14 | A `cfa4-audit` változtathatatlan, hash-elt eseménynapló | ◐ | Az ADR 0018 (audit) ezt írja elő, de a `crates/audit` ma **csak könyvtár**: kanonikus szerializálás és hash, adatbázis és parancsok nélkül (AU-1). Az `audit.list/verify/export` parancsok és a `cfa4_audit` séma még nincsenek. Az U5 (döntés–parancs összekötés) ezért AU-2-től függ |
| 15 | A `SessionMirror` 30 napos megőrzése minta | ✔ | `crates/store/src/mirror.rs`: `KEEP_DAYS = 30`, bounded csatorna (1024), eldob és számol |
| 16 | PostgreSQL FTS `tsvector`, magyar szótár és `pg_trgm` elérhetősége „ELLENŐRIZETLEN” | **részben ellenőrizve** | **PG 18-on ismétlendő, még nem ellenőrzött:** a `hungarian` szövegkeresési konfiguráció, a `pg_trgm` és az `unaccent` elérhetősége és működése PG 18-on (Ubuntu 26.04); a magyar ragozás minősége UTF-8 adatbázison; az, hogy az alkalmazásszerep `CREATE EXTENSION`-t futtathat-e (a két kiterjesztés PostgreSQL 13 óta „trusted”, ezt PG 18-on kell megnézni). A CFA4 PG 18-ra épül, ezért más főverzión készült mérés nem irányadó |
| 17 | A Media Intelligence-szel közös kereső, külön séma | ◐ | A `CFA4-MEDIA-INTELLIGENCE-001` és a `CFA4-DATA-PG-001` §4.5 a `tsvector`-t **`simple` konfiggal** tervezi (GIN), a `mi` séma még **nincs a migrációkban** (`migrate::components()` = `tasks`, `ai`, `cache`; PG-4, Qt6-átállás után). **Nem közös motor, csak közös elv**: a ctx-nek nem szabad előbb elkészülnie és a MI-t megkötnie. A MI FINAL 2.0 §6 szerint a `mi` séma bővítését a DATA-PG projekttel egyeztetve kell javasolni, a `cfa4-mi-search` a közös kereső felelőse |
| 18 | „Embedding nincs ebben a tervben” | ✔, de **indoklás pontosítandó** | A `CFA4-DATA-PG-001` pgvectort (`postgresql-18-pgvector` 0.8.1, Recommends) tervez a `mi` sémához. A ctx-hez nem kell, és a `ctx` ne függjön a pgvectortól |
| 19 | A `ctx` projektenkénti elkülönítése | ◐ | A DATA-PG-001 §4.1 szerepmodellje (`cfa4_owner_<séma>`, `cfa4_app_<séma>`, `cfa4_login`) **sémánként** szerepet ír elő. Az új `ctx` sémához új szerepek, migrációs komponens és `role.rs`-ellenőrzés kell. A 0.1 ezt nem említi |
| 20 | Az asszisztens-terv szabálya védi a prompt-injection ellen (§6) | **✘** | **Nincs asszisztens-terv.** Csak az `open-editors-parity.md` E3 szakasza létezik („jóváhagyva, MI-réteg után”; Qt6 panel, helyi OpenAI-kompatibilis végpont vagy telepített agent-CLI). Prompt-injection követelmény **egy van**: MI FINAL 2.0 §11 „prompt injectionnek ellenálló dokumentumfeldolgozás” (és §7: az LLM nem ír közvetlen SQL-t, a keresés nem függ kötelező LLM-től), de ez a MI dokumentumaira vonatkozik, nem az MCP-n visszaadott kimenetre. A `CFA4-SECURITY-001` a 5. kitett pontként megnevezi a vezérlőcsatornát és az MCP-t, de nem ezt a kockázatot. Új követelményként kell felvenni (§6) |
| 21 | Az asszisztens függősége a ctx, nem fordítva | ◐ | Fordítva is igaz: az E3 az **E1**-re (revízióhoz kötött szerkesztési terv, még nincs) és az **MI-rétegre** (AI F6, helyi LLM, a legkésőbbi kapu) épül. A C/C4 fázis ezektől függ, az A) nem |
| 22 | A Qt6-ban új panel kell | ◐ | Már van **Események panel** (`python/cfa4_qt/panels/events.py`, automation-id-k: `events.filter`, `events.list`, …) az `events.list` parancson (`EventLog`, 1000 bejegyzés, csak a munkamenet). A tartós napló ennek a **kiterjesztése** (előzmények/keresés fül), nem új panel |
| 23 | Az egész projekt-JSON felemészti a kis modell kontextusát | **nem mért** | Sehol nincs feljegyezve tényleges kimenet-méret. A `crates/automation/src/server.rs` egyetlen méretkorlátja a képméret (`max_side`), szöveges kimenetre nincs. Mérni kell (§7) |
| 24 | `docs/coordination.md` §2.11 szerint terv a `docs/plans/`-ba, PR-rel | ✔ | A 0.1 helyesen jelzi az ellentmondást a tulajdonosi szabállyal. **Megoldandó**, lásd §9 D7 |
| ＋ | SDK-hatás | ＋ | A `CFA4-sdk` (MIT OR Apache-2.0, worker-protokoll) **nem érintett**: a ctx nem worker és nem része a protokollnak. Kisebb dokumentációs eltérés: az SDK README „10 állapotot” említ, a `host.schema.json` 12-t sorol fel. Ezt itt nem javítjuk |
| ＋ | `CFA4-AI_modules` repó | ＋ | **Nem érintett és nem ide kerül.** Régebbi (2026-11-16), a `store` itt még csak PG-1 állapotú (nincs `ai`, `cache`, `mirror`). A ctx kódja a `CinemaFundArchitecture4`-be kerülne (ott él a teljes `store`, az `automation` és az `engine`) | **(felülírva: 1.1 D-A, 2026-12-13: a ctx kódja a CFA4-AI_modules-ba kerül)**
| ＋ | Projekt-revízió | ＋ | A motor `Session.revision` számlálót és `Event::ProjectChanged{revision}` eseményt ad (`commands.rs:1343–1347`). A C4 ellenőrzőpontja erre köthető |
| ＋ | Mentés/biztonsági másolat | ＋ | `CFA4-DATA-PG-001` R7/P9: élő RPO ≤ 5 s, napi külső mentés RPO 24 óra; a D-14 szerint az `mi` és a `cache` **benne van** a mentésben, ha a méret engedi. A ctx tartalma (hibalogok, átiratok, projektnevek) érzékeny lehet, ezért alapból **ne** kerüljön a mentésbe (§6, D9) |
| ＋ | Sémaszabályok (DATA-PG §6) | ＋ | Minden sémának pontosan egy migrációs eszköze van; **sémák közötti idegen kulcs nincs**, a hivatkozás UUID, az épséget alkalmazásszintű ellenőrzés adja; a `cfa4-db-setup migrate` egy belépési pont, rögzített sorrendben. A ctx-nek is így kell (nincs FK a `tasks`-ra) |
| ＋ | Szerepek és DDL (DATA-PG §4.1, §6) | ＋ | Migráció csak `SET ROLE cfa4_owner_<séma>`-val; az alkalmazásszerep nem végezhet DDL-t (kivétel csak az `mi` modellenkénti indexe, D-6). A `ctx`-re ez a kivétel **nem** vonatkozik |
| ＋ | Valódi PG a CI-ben (DATA-PG P15, §10) | ＋ | Az átvétel feltétele a valódi PostgreSQL 18-as CI-job, `cargo xtask layers` és a DB nélküli út tesztje; a „kimarad, ha nincs PG” csak helyi fejlesztésre jó. A C2 átvételi feltétele ezt is tartalmazza |
| ＋ | Elsőbbség (MI §10) | ＋ | Interaktív szerkesztés az indexelés előtt (R és P1 osztály a P2 előtt). A ctx írója ennél is alacsonyabb: sosem blokkol (§4.3) |
| ＋ | Időhivatkozás (MI §6, `cfa4-mi::TimeAnchor`) | ＋ | Idővonal-hivatkozásnál a ctx a meglévő `TimeAnchor` (`Tick`, félig nyitott tartomány) típust használja, nem új időmodellt |

## 3. Mi igaz a donor elveiből, és mi vihető át

| Donor-elv | Átvihető? | A CFA4-ben |
|---|---|---|
| Nagy kimenet helyett kis, relevancia-alapú válasz + visszakereshető teljes tartalom | **Igen** | C1: kivonat + `ctx://` hivatkozás (MCP resource link) |
| Méretküszöb (4 KiB fölött indexel, 16 KiB fölött terel) | Elv igen, **számok nem** | A számokat a saját kimeneteken mérjük (§7), a donorét nem vesszük át |
| Resume-blokk ≤ 2 KiB | Elv igen | C4, de csak az E1/E3/F6 után |
| Hook, amely mindig 0-val lép ki | Elv igen (a költségvetés hibája soha ne akassza meg az MCP-t) | A költségvetés hibája esetén a teljes eredeti válasz megy (fail-open a **méretre**; a redaktor viszont fail-closed, §6) |
| `ctx_execute` kódfuttatás | **Nem** (nem izolál, §1 pont 4) | Helyette típusos vetítés (§4.2) |
| SQLite FTS5 + BM25 + RRF | Nem szó szerint | PostgreSQL FTS (`simple`, GIN) + `pg_trgm`; a MI-vel azonos alapelv |
| Zero telemetry, projektenkénti adat, `ctx_purge` | **Igen** | §6 |

## 4. Hová illik pontosan a kód

### 4.1 C1 – Kimenet-költségvetés: `cfa4-automation` (L5) + új `cfa4-ctx` (L2)

- **Miért itt:** az MCP-szerver (`crates/automation`) a közös pont **mindkét módban**. Headless módban a folyamaton belüli `Session`-t hajtja, bridge módban a futó alkalmazást (a Qt-ablakot is: `docs/qt-gui.md` 51–53) a vezérlőcsatornán át. A költségvetés a **szállítási rétegben** él, nem a motorban, mert a Qt UI-nak és a CLI-nek a teljes eredmény kell. Így a befagyasztott egui-hoz sem kell nyúlni.
- **`cfa4-ctx` (L2, új crate):** tiszta logika, adatbázis és I/O nélkül, `unsafe` nélkül, az `AGENTS.md` §0 szerint (`Result`, nincs `unwrap`/`panic`, korlátos allokáció, korlátos rekurzió). Tartalma: kimenet-osztályozó (típusos JSON, napló/szöveg, hibakimenet), költségvetés-kezelő (bájtkorlát, kivonat, kihagyott méret jelzése), hivatkozás-típus (`CtxRef`).
- **Kapcsolat a `cfa4-automation`-nel:** a tool-eredmény (`command_run`, `doc_inspect`, `sequence_inspect`, `jobs.list`, …) a költségvetésen megy át. Ha a méret a küszöb alatt van, **változatlanul** megy. Fölötte: kis kivonat + `ctx://…` hivatkozás, a teljes tartalom az MCP-folyamat **memóriájában** marad (LRU, bájtkorláttal).
- **Visszakeresés:** MCP resource (`resources/read` `ctx://<id>?offset=&limit=` lapozással) és egy vékony `ctx_get` tool azoknak a kliensoknak, amelyek resource-t nem olvasnak. A szerver már ad resource-okat (`cfa4://document`, `cfa4://commands`, `ttlMs`/`cacheScope`).
- **Kapcsoló:** alapból **ki**; bekapcsolás `--budget <bájt>` kapcsolóval vagy tool-paraméterrel. Így senki meglévő munkafolyamata nem változik, és a helyi modell profilja (kisebb keret) külön állítható. (A `cfa4-cli mcp` ma minden ismeretlen kapcsolót elutasít, ezért új kapcsolót a súgóban és a `docs/agents.md`-ben is fel kell venni.)
- **Nincs adatbázis, nincs motor-módosítás, nincs Qt-módosítás.** A handle csak az MCP-folyamat élettartamáig él (tudatos korlát; a tartósság a C2).
- **„Minden parancs” szabály (`CLAUDE.md`):** a `ctx_get`/resource az MCP-folyamat helyi állapotát olvassa, nem a motorét, ezért nem engine-parancs. Ez **kivétel a szabály alól**, amit az ADR-ben rögzíteni kell (D6). A C2 már valódi engine-parancsokat ad (`ctx.search` stb.).

### 4.2 Típusos vetítés és lapozás (a `ctx_execute` helyett)

A donor legnagyobb megtakarítása azért adódik, mert az agent egy szkripttel csak a szükséges adatot kéri. A CFA4-ben ugyanezt **kód futtatása nélkül** lehet adni, a meglévő inspect-parancsokra épülő paraméterekkel: `fields` (mely mezők), `range` (`Tick`-tartomány), `track`, `limit`/`offset`, és összegző nézetek (klipszám sávonként, effektek típus szerint). Ez a motor parancsainak bővítése (L4), ezért külön engedélyt kér. **Még nem tudjuk, mely inspect-parancsok támogatnak ilyet**: C0-ban fel kell mérni (§7). Várakozás: ez adja a nagyobb megtakarítást, a C1-es általános kivonat a háló alatta.

### 4.3 C2 – `ctx` séma és tartós napló

- **Migráció:** új komponens a `crates/store/src/migrate.rs::components()` listájában (`("ctx", CTX)`), `up` és `down` lépéssel, a meglévő minta szerint. Szerepek: `cfa4_owner_ctx` / `cfa4_app_ctx` (DATA-PG-001 §4.1).
- **Trait és tartalék:** `CtxBackend` a `cfa4-ctx`-ben, `CtxStore` (PostgreSQL) a `cfa4-store`-ban, `MemoryCtxStore` memóriában ugyanazzal a szerződésteszttel, mint a `TaskBackend`. Szerver nélkül a napló a munkamenet végéig él, és a felület ezt kimondja.
- **Bekötés:** a motor `Session` tartja a `Box<dyn …>`-t, a `cfa4-cli serve` (és az új C2-ben a `mcp`) köti be, pontosan mint a `set_journal`. Írás háttérszálon, korlátos csatornán, eldob és számol (`SessionMirror` minta); **nem blokkolhatja a lejátszást vagy a renderelést**.
- **Források:** az `EventLog` (`panels.rs`, 1000 bejegyzés, csak memória), a `jobs.list` eredménye, a `tasks.session_task` és `tasks.run_history`, az export- és QC-napló. **Nem másoljuk** azt, ami már megvan (`ai.job`, `tasks.*`), csak hivatkozunk rá.
- **Keresés:** `tsvector` GIN-nel, **`simple` konfiggal** (mint a MI-terv és a DATA-PG §4.5; a napló nagy része angol műszaki szöveg), `pg_trgm` részszó- és útvonal-keresésre. A `hungarian` konfig opció a felhasználói szövegekre, de csak a MI magyar benchmarkjának (DEV-17) eredménye után. A pgvectort **nem** használjuk. A ctx **csak a saját naplójában** keres; általános keresőmotor (hibrid, szemantikus) a MI `cfa4-mi-search` modulja, azt nem duplikáljuk. A lekérdezés típusos paraméterekből épül, az agent **nem** adhat át nyers SQL-t (MI §7).
- **Kiterjesztések:** a `pg_trgm` és az `unaccent` létrehozását a `cfa4-db-setup` végzi (superuser), a pgvector 6. lépésének mintájára (DATA-PG §5.2); az alkalmazásszerep nem hoz létre kiterjesztést.
- **Sémaszabályok:** UUIDv7 azonosító és `timestamptz` (P5); nincs idegen kulcs más sémára; a hivatkozott task-azonosító szöveg, amíg a D-5 `uuid`-átállás nem fut; a migrációs sorrendbe a Rust-komponensek közé kerül (`audit → files → backlot → Rust-komponensek`).
- **DB-kiesés:** futás közben a ctx író memóriába ír, eldob és számol, visszatéréskor nem pótol (a DATA-PG §5.8 „nincs átállás” szabálya a feladatsorra vonatkozik; a ctx-nél nincs kétszeri indítás, ezért ez az enyhébb szabály elég). Hiányzó szerver: `DB_SERVER_MISSING`, memória-tartalék.
- **Eredeti kimenet tárolása:** **nem a `cache` séma.** Saját, a `ctx` sémához tartozó tároló (a nagy törzs fájlként `<data dir>/ctx/` alatt SHA-256 névvel, az index a `ctx` sémában), saját megőrzési szabállyal (nincs LRU-kiszorítás). A méretkorlát és a figyelmeztetés a felhasználóé.
- **Parancsok (engine, azonosító, menüút, automation-id):** `ctx.search`, `ctx.get`, `ctx.stats`, `ctx.purge`, `ctx.retention.set`. A `ctx.checkpoint`/`ctx.resume` a C4-gyel jön.
- **Audit:** a `ctx` nem audit. Ahol egy bejegyzés auditköteles művelethez tartozik, az `audit` esemény azonosítóját (`event_id`) tárolja hivatkozásként, nem másolja a tartalmat. Ez AU-2-től működik (ma csak a könyvtár van meg).

### 4.4 C3 – Qt6

Nem új panel: az **Események panel** (`python/cfa4_qt/panels/events.py`) kap „Előzmények” fület (keresés, szűrő projekt/job/idő/szint szerint, méret, megőrzés, törlés). Új automation-id-k a meglévő névkonvenció szerint (`events.history.*`). Szöveg csak `i18n/*.tsv`-ben (`AGENTS.md`: nincs más fordítókönyvtár). A panel a `cfa4-cli serve` csatornán át kéri az adatot, nem fér az adatbázishoz. Wayland és X11 képernyőkép: `--smoke --screenshot`.

### 4.5 C4 – Ellenőrzőpont és folytatás (korlátozott)

Tartalma (cél, elvégzett lépések, nyitott kérdések, `Session.revision`, hivatkozások) az E1 szerkesztési terv és az E3 asszisztens-munkamenet modelljére épül, **amelyek ma nem léteznek**. Az `AI ADR 0008` projektverzió-ellenőrzése (az Alkalmazás előtt) a megfelelő párja. Addig a C4 nem ütemezhető, és nem is szabad előre megtervezni a modelljét.

## 5. Valós ütközések és kockázatok

| # | Ütközés / kockázat | Hatás | Kezelés |
|---|---|---|---|
| K1 | **Licenc:** a donor ELv2 | Szabályszegés, ha kód, szöveg vagy tesztadat átkerül | Clean-room, a donor forrását nem olvassuk a megvalósításhoz, nincs függőség, ADR |
| K2 | **Motor ↔ store réteghatár:** a motor nem érheti el a `cfa4-store`-t | A 0.1 ábrája félrevezető | Trait az L2-ben, bekötés L6-ban (§4.3). `cargo xtask layers` ellenőrzi |
| K3 | **`cache` séma LRU** törölné az eredeti kimenetet | Elveszett hibalog éppen akkor, amikor kellene | Saját tároló, saját megőrzés (§4.3) |
| K4 | **„Minden parancs” szabály** vs. MCP-oldali handle | Szabálykivétel | ADR (D6); a C2 már parancs |
| K5 | **Befagyasztott egui** (csak hibajavítás) | Az egui-oldali bridge nem módosítható | A C1 az MCP-folyamatban él, az egui-hoz nem nyúl |
| K6 | **Kivonat elrejt egy kritikus sort** | Az agent téves következtetése | Típusos JSON-nál a szerkezet (kulcsok, darabszámok) mindig megmarad; naplónál a hiba/panic/kilépési kód sorai mindig bekerülnek; mindig jelzi a kihagyott méretet és a hivatkozást; teszt: „nincs elveszett hiba” |
| K7 | **Prompt-injection:** az archívumból visszakeresett szöveg (átirat, hibalog, projektnév) utasításnak hat | Az agent illetéktelen parancsot futtat | A MI §11 csak a MI dokumentumfeldolgozására ír elő védelmet (§2 #20); az MCP-kimenetre nincs. C1 előtt követelményként fel kell venni az E3 és a `CFA4-SECURITY-001` tervbe: a visszakeresett tartalom adat; az eredmény jelölt; destruktív parancs külön jóváhagyás (`destructiveHint`) |
| K8 | **Érzékeny tartalom** (kiadatlan film átirata, ügyfélnév, forgatókönyv) a naplóban és a napi mentésben | Titoktartási sérülés | §6: alapból nem kerül a mentésbe, rövid megőrzés, projekttörléskor törlődik |
| K9 | **Dupla tömörítés:** ha a felhasználó agentjében már fut a donor pluginja (ELv2, a felhasználó saját telepítése), a két réteg összeakadhat | Zavaros kimenet | Alapból ki van kapcsolva (§4.1); dokumentálni, hogy egyszerre ne kapcsolják be |
| K10 | **Hasznosság bizonyítatlan** | Felesleges munka | A C0 mérés dönt (§7). Ha a valódi kimenetek kicsik, a C1 elmarad |
| K11 | **PG 18 / Ubuntu 26.04 nem ellenőrzött** | Gyengébb keresés | C0: PG 18-on, UTF-8 adatbázison mérni; tartalék: `simple` + `ILIKE` |
| K12 | **Qt6 elsőbbsége** (VISION §6: Qt6-felület, paritás az első) | Erőforrás-elvonás | A C1 kicsi és Qt-független; a C2/C3 a Qt6-felület befejezése után (D3) |
| K14 | **Átfedés a DATA-PG-vel és a MI-vel** (`coordination.md` §2.8, §2.10): új séma, új szerepek, mentési sor | Projektek közti ütközés, tulajdonosi jóváhagyás nélküli tervmódosítás | A ctx nem módosítja a DATA-PG/MI szövegét; C0-ban javaslatot ad, a tulajdonos és a gazda együtt dönt, a döntés a `docs/coordination-log.md`-be kerül (D9). Addig a C2 nem indul |
| K15 | **A DATA-PG elavult a main-hez képest** (§0 #7) | Hibás kiinduló feltevés | A C2 előtt a tényleges migrációs láncot (`migrate::components()`) kell alapul venni, nem a DATA-PG táblázatát |
| K16 | **Két kereső** (ctx és MI) | Karbantartási teher | A ctx csak saját naplót keres, a MI-ét nem; közös segédkód csak a MI-vel egyeztetve |
| K13 | **Közös fájlok** (`Cargo.toml`, `migrate.rs`, `i18n/*.tsv`): a `coordination.md` §2.5 szerint csak a saját sor | Merge-ütközés | Csak a saját sort adjuk hozzá, nem rendezünk át |

## 6. Adatvédelem, offline, biztonság

- **Alapértelmezés: helyi, és a költségvetés alapból ki van kapcsolva.** Nincs telemetria, nincs felhő, nincs automatikus frissítés (VISION §2.3).
- **Felhős modell:** tilos marad, amíg a VISION §8 nyitott döntése nincs lezárva (D5).
- **Redaktálás:** API-kulcs, token, jelszó, e-mail, home-könyvtár és felhasználónév az archívumba kerülés előtt maszkolódik. A redaktor hibája esetén a bejegyzés **nem** kerül mentésre (fail-closed). A költségvetés méret-oldala viszont fail-open (hiba esetén az eredeti válasz megy), mert egy hibás tömörítő nem akaszthatja meg az MCP-t. **A redaktálás nem véd a tartalmi titkok ellen** (átirat, forgatókönyvrészlet): ezt csak a rövid megőrzés, az opt-in és a mentésből való kihagyás kezeli.
- **Megőrzés:** javaslat 30 nap és projekttörlésig (`SessionMirror` minta), projektenként állítható, `ctx.purge` projekt/job/idő szerint, méretkorlát és figyelmeztetés.
- **Mentés:** a `ctx` séma alapból **kimarad** a `CFA4-DATA-PG-001` napi külső mentéséből. Indok: tartalmi titok kerülhet bele (átirat, forgatókönyvrészlet, ügyfélnév), és a mentés célját a felhasználó választja (R2). Ez **eltér a D-14 mintától** (`mi`, `cache` benne van), mert a ctx nem származtatott és nem újraépíthető, hanem rövid életű előzmény. A felhasználó bekapcsolhatja. A DATA-PG §5.6 táblázatába új sor kell (D9).
- **Hozzáférés:** csak a helyi felhasználó (Unix-socket, `cfa4map`), projekt szerinti szűrés minden lekérdezésben, `cfa4_app_ctx` szerep (csak DML, DDL nem).
- **Never crash (`AGENTS.md` §0):** hostile bemenet (óriás kimenet, érvénytelen UTF-8, hosszú sor, vezérlőkarakter, nulla hosszú tartomány) hibaként kezelendő; korlátos allokáció; a háttérszál `catch_unwind` alatt; mutation-fuzz a feldolgozókra; minden hibajavításhoz regressziós teszt.
- **Nincs kódfuttatás.** A `crates/sandbox` (CFA4-SECURITY-001, B1) független marad.

## 7. C0 – amit először meg kell mérni (jóváhagyás után, kódváltoztatás nélkül)

| Mérés | Hogyan | Döntés, amit eldönt |
|---|---|---|
| MCP-kimenetek valós mérete | `cfa4-cli mcp --demo` és egy szintetikus nagy projekt (pl. 200 és 2000 klip): `doc_inspect`, `sequence_inspect`, `project_inspect`, `jobs.list`, `effects.*` kimenete bájtban és becsült tokenben | Megéri-e a C1 egyáltalán (K10) |
| Meglévő vetítési paraméterek | Mely inspect-parancsok kapnak már `fields`/`range`/`limit`-et | A §4.2 hatóköre |
| Export-/QC-napló méret | Valós exportnapló és QC-jelentés (`cfa4-cli export`, `qc`) | Kell-e a C2 |
| PG 18 + UTF-8 keresés | Eldobható PG 18-as klaszteren (`testdb.rs` minta, Unix-socket): `simple` konfig és `pg_trgm`/`unaccent` a ctx-naplón (angol hibasorok, ékezetes projektnevek). **A magyar ragozás minőségét nem mi mérjük:** az a MI F0/DEV-17 magyar benchmarkja; a ctx annak eredményét veszi át. A kiterjesztést a `cfa4-db-setup` hozza létre | K11, a keresés beállítása |
| Teljesítmény | Lejátszás- és render-képkockaidő a naplóírás alatt a referenciagépen (`docs/development/reference-machine.md`) | „Nem lassít” (kihagyott fizikai teszt esetén `coordination.md` §2.14) |

A donor számait **nem** fogadjuk el; a CFA4 saját kimenetein mért előtte/utána jegyzőkönyv az átvételi feltétel.

## 8. Fázisterv (0.2; minden fázis külön tulajdonosi engedélyt kér)

| Fázis | Tartalom | Belépési feltétel | Átvételi feltétel |
|---|---|---|---|
| **C0** | ADR (hatókör, licenc: csak elvek, „minden parancs” kivétel, mentésből kihagyás) + a §7 mérések + prompt-injection követelmény felvétele az E3/SECURITY tervbe + **javaslat a DATA-PG módosítására** (§4.2 sor, §4.1 szerepek, §5.6 mentés) és egyeztetés a MI-vel (§2.8) | Ez a terv jóváhagyva | ADR a `main`-ben; mérési jegyzőkönyv; döntés: megéri-e a C1 |
| **C1** | `cfa4-ctx` mag + `cfa4-automation` költségvetés + memória-handle + `ctx://` resource, `--budget` | C0, a mérés igazolja | Egység- és hostile-tesztek, mutation-fuzz; mért kimenet-méret előtte/utána valós CFA4-kimeneteken; „nincs elveszett hiba” teszt; `command_list` annotációs teszt (a `docs/agents.md` konvenciói) |
| **C1b** | Típusos vetítés/lapozás a motor inspect-parancsain (§4.2) | C1, külön engedély (motor L4) | Parancsonkénti tesztek, hostile-paraméter tesztek |
| **C2** | `ctx` séma + szerepek, `CtxBackend` (PG és memória), kimenet-tároló, `ctx.search/get/stats/purge/retention.set`, bekötés `serve`-ben és `mcp`-ben | C1 (vagy a C0 mérés közvetlen igénye), a `store` migrációs lánca, **a Qt6 befejezése (D3)** | Szerződésteszt mindkét háttéren; projekt-elkülönítési teszt; szerepjogosultsági teszt (nincs DDL az alkalmazásszerepből); migráció oda-vissza valódi PG 18-on a CI-ben, nem `skipped` (DATA-PG P15); DB nélküli út teszt; `cargo xtask layers`; kereső-teszt angol és ékezetes mintán; „nem lassít” mérés |
| **C3** | Előzmények fül az Események panelben, i18n, automation-id-k | C2 | Qt-teszt, képernyőkép Wayland és X11 |
| **C4** | Ellenőrzőpont és folytatás | **E1 + E3 + AI F6 kész**, külön terv | Összeomlás/újraindítás utáni folytatás teszt |
| **C5** | Keményítés: adatvédelmi átvizsgálás, teljesítmény, dokumentáció | C1–C3 | Biztonsági átnézés; kihagyott fizikai tesztek feljegyzése |

A fázisok kapuk, nem hónapok; időbecslést szándékosan nem adunk.

## 9. Döntések (István, 2026-11-28: az ajánlások mind elfogadva; D1 = C0 mérés most, a többi kapunként külön engedéllyel; D7: a repóba kerülés módját még meg kell kérdezni)

1. **D1 – Hatókör.** Ajánlott: **C0 mérés most, C1 csak ha a mérés indokolja, C2/C3 később, C4 elhalasztva** (a 0.1 A+B+C csomagja helyett). Alternatíva: csak B (tartós napló), vagy elvetés.
2. **D2 – Licenc.** Ajánlott: a donor ELv2 kódja nem kerül be, csak az elvek, a forrást a megvalósításhoz nem olvassuk. Kérdés: a donor pluginjáról (amit a felhasználó **maga** telepíthet a saját agentjébe) szóljon-e a dokumentáció egy figyelmeztetésig (K9), vagy ne említsük?
3. **D3 – Ütemezés.** Ajánlott: a C1 kicsi és Qt-független, korábban is mehet; a C2/C3 a Qt6-felület befejezése után (VISION §6).
4. **D4 – Megőrzés és mentés.** Ajánlott: 30 nap és projekttörlésig, és a `ctx` séma alapból **kimarad** a napi mentésből. Alternatíva: rövidebb/hosszabb, vagy mentésben.
5. **D5 – Felhős modell.** Ajánlott: marad tilos, a VISION §8 nyitott döntésétől függetlenül.
6. **D6 – „Minden parancs” kivétel.** A C1 handle-visszakeresése az MCP-folyamat helyi állapota, nem engine-parancs. Elfogadod ezt a kivételt (ADR-ben rögzítve), vagy a C1 is a motorba kerüljön (akkor a bridge-ben a futó alkalmazás is módosul, és az egui-nál ez nem megengedett)?
7. **D7 – Hova kerüljön a jóváhagyott terv.** A `coordination.md` §2.11 a tervet PR-rel a `docs/plans/`-ba írja elő; a te szabályod szerint a jóváhagyás `.md` fájlban történik, PR nélkül. Jóváhagyás után kérdezzem meg a repóba kerülés módját, és a gazda lássa a döntést?
8. **D8 – A 0.1 felülírása.** Elfogadod, hogy a 0.2 sorrendje (C1 önálló, adatbázis nélkül; C4 elhalasztva) felváltja a 0.1 fázisait?

**Új a 0.3-ban (a két terv teljes elolvasása miatt):**

9. **D9 – Átfedés és sémamódosítás.** A ctx új sémát (`ctx`), szerepeket és mentési sort kér a DATA-PG-ben, és a MI keresésével érintkezik. Ajánlott: a C0-ban javaslatot írunk (a DATA-PG/MI szövegét **nem** módosítjuk), a gazda és te együtt döntötök (`coordination.md` §2.8), a döntés a `docs/coordination-log.md`-be kerül, és a C2 addig nem indul. Ugyanitt: megerősíted-e, hogy a `ctx` a D-14-től eltérően **kimarad** a napi mentésből (az indok javítva, §6; a D4-ben ezt az eredeti indokkal fogadtad el)?

## 10. Hol tart a terv, és mit nem ellenőriztem

A terv jóváhagyva; a C0 a `claude/project-thread-ht1ub6` ágon fut. Kódváltozás a C0-ban nincs (csak dokumentum és mérési jegyzőkönyv). Az alábbi „nem ellenőriztem” lista a 0.3 állapotát rögzíti; a C0 mérési jegyzőkönyve (`docs/audit/CTX-C0-MEASUREMENTS-2026-11-28.md`) ezt frissíti.

**Nem ellenőriztem / korlátok:**
- A CFA4-ot nem fordítottam és nem futtattam, ezért az MCP-kimenetek valódi mérete **nem mért** (§7).
- A PostgreSQL-próbát (szövegkeresés, `pg_trgm`, `unaccent`, UTF-8-as magyar ragozás, a kiterjesztések „trusted” jellege) **PG 18-on kell elvégezni, még nem futott**; a „trusted” jelleg jelenleg tudásból való, nem tesztelt.
- A donor kódját szándékosan nem olvastam; a donorról szóló állítások a `README.md`, `LICENSE` és `package.json` szövegén alapulnak (2026-11-28). A donor mérései önbevallottak.
- Nem néztem végig minden inspect-parancs paraméterezését (§4.2 hatóköre C0-ban dől el), és az `audit.*` parancsok hiányát a crate leírásából és forrásából, nem teljes kereséssel állapítottam meg.
- A `CFA4-MEDIA-INTELLIGENCE-001` (FINAL 2.0, 266 sor) és a `CFA4-DATA-PG-001` (1.0, 644 sor) szövegét a 0.3-hoz **teljes egészében elolvastam**. A DATA-PG által hivatkozott többi dokumentumot (TASKSTORE-PG-001, EVENT-FABRIC, ADR-0009, KDENLIVE-terv) nem olvastam végig.


---

# 2. fejezet – 1.1-FINAL (korábbi fájl: `CFA4-APP-CONTEXT-MODE-001.md`)

# CFA4-APP-CONTEXT-MODE-001 1.1 FINAL: a megvalósítás helye

Állapot: FINAL, jóváhagyva (István, 2026-12-13: "a javaslataimat elfogadom, véglegesítsd őket"). Döntés: az AI helye a ubuntuokos/CFA4-AI_modules. Nincs PR; a repóba kerülés (docs/plans, R1.14a) külön István-jóváhagyásra vár.

## 1. Mi változik az 1.0-hoz képest
Az 1.0 69. sora szerint a `cfa4-ctx` és az MCP-oldali kód a fő repóba (CFA4-editor) kerülne. Az új döntés szerint az AI-alkalmazások, köztük a Context Mode (`cfa4-ctx` mag, kimenet-költségvetés, `ctx://` resource, asszisztens-oldali használat) a **CFA4-AI_modules** repóba kerülnek. A terv többi része (C0–C3 sorrend, ADR 0017 szerinti költségvetés, PG 18, "kód csak külön engedéllyel") változatlan.

## 2. Ami az editorban marad (nem AI)
- C0 már beolvasztott anyaga: ADR 0017, mérés, OOM-fix (`edit_group`). Ez motor- és dokumentációs rész, nem költözik.
- Az `engine` (L4) parancsai, köztük a `sequence.inspect` szűrés (C1b): motor-módosítás, az editorban készül (a mérés: 200 klipnél 417 KB kimenet; ma csak `{"item":id?}` paraméter van). A Context Mode ezt fogyasztja.
- Az undo (UNDO-STRUCTURE-SHARING-001) nem AI, az editorban marad.

## 3. Ami az AI_modules-ba kerül
- `cfa4-ctx` (L2, tiszta logika): kimenet-osztályozó, költségvetés-kezelő, `CtxRef`, `CtxBackend` trait.
- Az MCP/automation oldali költségvetés-réteg és a `ctx://` resource, amennyiben az AI_modules `automation` crate-je a szinkron után megegyezik az editoréval.
- `CtxStore` (PostgreSQL, PG 18) a `cfa4-store`-ban, `MemoryCtxStore` tartalékkal.
- A DATA-PG-javaslat sémamódosítása (C2).

## 4. Előfeltételek és kockázatok (ellenőrzendő)
1. **Szinkron:** az AI_modules `store`, `tasks`, `speech`, `tts` crate-jei ma eltérnek az editoréitól (23, 18, 12, 3 eltérő fájl). A SYNC-1 (AI_modules #68) hozza helyre; a C1 csak ennek beolvasztása után indulhat, nyitott PR-ra nem építünk (coordination §2.1).
2. **Réteghatár:** a motor (L4) nem függhet a `cfa4-store`-tól (L5); a ctx tiszta L2 marad, a bekötés az `apps/cfa4-cli`-ben történik. Ez a két repóban egyezően ellenőrzendő (`cargo xtask layers`).
3. **Két repó, egy funkció:** a `sequence.inspect` szűrés (editor) és a költségvetés-réteg (AI_modules) külön PR-ban, külön gazdával halad; a C1 mérési kapuja (előtte/utána kimenet-méret) a két repó összekötött állapotán futna. Javaslat: C1b először az editorban, C1 utána az AI_modules-ban.
4. **Gazda:** az AI_modules beolvasztását az AI_modules-szal foglalkozó gazda végzi; "Gazda: …" issue a CFA4-AI_modules-ban.
5. **Dokumentum-helyek:** a jóváhagyott terv (1.0 + ez az 1.1) a CFA4-AI_modules `docs/plans`-ába kerül (jóváhagyás után, változatlanul, R1.14a). Az editorban lévő másolat (1.0, DATA-PG) marad, a fejlécébe csak hivatkozás kerülne, ha István kéri.

## 5. Elfogadott döntések (2026-12-13)
- D-A (elfogadva): a `cfa4-ctx` és a költségvetés-réteg az AI_modules-ba kerül.
- D-B (elfogadva, az ajánlott ág): a `sequence.inspect` szűrés (C1b) az editorban készül (motor-módosítás, nem AI).
- D-C (elfogadva): a C1 indulása a SYNC-1 beolvasztása után.

Kód nem készül, amíg István külön nem engedélyezi a C1 indítását (és a SYNC-1 be nem olvadt).


---

# 3. fejezet – DATA-PG-JAVASLAT (korábbi fájl: `CFA4-APP-CONTEXT-MODE-001.md`)

# CFA4-APP-CONTEXT-MODE-001 – javaslat a CFA4-DATA-PG-001 módosítására (C0)

> **Állapot:** a tulajdonos (`ubuntuokos`) `.md` fájlban jóváhagyta, 2026-11-29; véglegesítve. A DATA-PG átvezetéséről a tulajdonos és a gazda még dönt.
> A `CFA4-DATA-PG-001` és a `CFA4-MEDIA-INTELLIGENCE-001` szövegét ez a fájl nem módosítja. A tulajdonos és a gazda
> együtt dönt (`docs/coordination.md` §2.8). **Már elfogadott, a javaslattól független:** a terv D4 döntése (30 napos megőrzés, a `ctx` kimarad a napi mentésből; 2026-11-28).
> **Terv:** [`CFA4-APP-CONTEXT-MODE-001.md`](CFA4-APP-CONTEXT-MODE-001.md) · **ADR:** [ADR 0017](../adr/ADR-0017-context-budget.md)

## 1. Miért kell

A `ctx` munkanapló új PostgreSQL-sémát igényel. A DATA-PG szerint minden sémának egy gazdája és egy migrációs
eszköze van, a szerepeket sémánként a §4.1 rögzíti, és a mentés rétegeit az §5.6. Az új séma ezért a DATA-PG
három helyét érinti. A MI-vel nincs közös tábla, de a keresés elve közös.

## 2. A javasolt módosítások

| Hely a DATA-PG-ben | Javasolt változás | Indok |
|---|---|---|
| §4.2 sématérkép | Új sor: `ctx` · `cfa4-store` · fázis: C2 (a Qt6-felület befejezése után) · tartalom: munkanapló-index (esemény, job, export- és QC-napló kivonata, `ctx://` hivatkozások), megőrzési szabály · forrás: ADR 0017 | Egy gazda, egy migrációs eszköz (§6) |
| §4.1 szerepek | `cfa4_owner_ctx`, `cfa4_app_ctx` a szokásos mintával. **A D-6 kivétel (alkalmazásoldali DDL) a `ctx`-re nem vonatkozik.** | Az alkalmazásszerep nem végez DDL-t |
| §5.2 beállító lépés | A `pg_trgm` és az `unaccent` kiterjesztés létrehozása a `cfa4-db-setup`-ban (superuser), a pgvector 6. lépésének mintájára, `IF NOT EXISTS` | Az alkalmazás nem hoz létre kiterjesztést |
| §5.6 mentés | Új sor: `ctx` · **alapból nincs a napi mentésben** · RTO: nincs (rövid életű előzmény) · a felhasználó bekapcsolhatja. **A D-14 mintától tudatosan eltér.** | Tartalmi titok (átirat, forgatókönyvrészlet, ügyfélnév); a `ctx` nem származtatott, nem újraépíthető |
| §6 migráció | A `ctx` komponens a „Rust-komponensek” csoportban, a `tasks`, `ai`, `cache` után. Nincs idegen kulcs a `tasks`-ra; a task-azonosító szöveg, amíg a D-5 `uuid`-átállása nem fut | Sémák közötti idegen kulcs tilos |
| §10 tesztek | A `ctx` migrációja oda-vissza valódi PostgreSQL 18-on a CI-ben, a DB nélküli út tesztje a `MemoryCtxStore`-ral | P15 |
| §1.4 kiindulási állapot | Frissítendő a main-hez (`4e6f9b0b`): a `tasks` sémában már van `schedule`, `checkpoint`, `estimate`, `run_history`, `session_task`; megvan az `ai` és a `cache` séma és a `SessionMirror` | A táblázat 2026-11-15-i, elavult |

## 3. A MI-vel való viszony (nincs módosítási kérés)

- A `ctx` csak a saját naplójában keres (`simple` konfig, GIN, `pg_trgm`), mint a MI §6 és a DATA-PG §4.5 `mi.transcript` indexe. A `cfa4-mi-search` marad a közös, hibrid és szemantikus kereső felelőse.
- A magyar keresési minőség a MI F0/DEV-17 magyar benchmarkjának feladata; a `ctx` az eredményét veszi át (a `hungarian` konfig opció).
- Idővonal-hivatkozásnál a `ctx` a `cfa4-mi::TimeAnchor` típust használja (`Tick`, félig nyitott tartomány).
- A MI §11 prompt-injection követelménye csak a MI dokumentumaira szól; az MCP-kimenetre vonatkozó követelmény felvételét az E3 és a `CFA4-SECURITY-001` tervbe a `ctx` külön javasolja (a C1 belépési feltétele).

## 4. Döntés (a tulajdonos és a gazda tölti ki)

| Kérdés | Ajánlás | Döntés |
|---|---|---|
| Felvehető-e a `ctx` séma a DATA-PG sématérképébe? | Igen, a fenti módosításokkal | a javaslatot a tulajdonos jóváhagyta (2026-11-29); a gazda döntése: _nyitott_ |
| Marad-e a `ctx` a napi mentésen kívül? | Igen (alapból kimarad) | a tulajdonos a D4-ben 2026-11-28-án elfogadta; a DATA-PG-be vezetéséről: _nyitott_ |
| Ki vezeti át a DATA-PG módosításait? | A gazda, külön PR-ban | _nyitott_ |


---

## Változásnapló
- 2026-12-19: a három fájl egy projektfájllá egyesítve (CFA4-PLANS-DUPLIKACIO-001 10. fejezet 2.7); az 1.0 69. sora mellé „felülírva: 1.1 D-A (2026-12-13)”.

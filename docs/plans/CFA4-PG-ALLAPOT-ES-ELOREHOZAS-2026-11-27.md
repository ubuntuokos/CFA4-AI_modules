# CFA4 PostgreSQL-réteg: állapot, hiányok és előrehozott sorrend

> **Állapot:** JÓVÁHAGYÁSRA (md, nem PR). **Dátum:** 2026-11-27, élő GitHub-adatok alapján (CFA4 main `8fcccfe1`, 2026-11-27 21:35 UTC).
> **Alap:** `docs/plans/CFA4-DATA-PG-001-1.0.md` (VÉGLEGES 1.0, István 2026-11-15), `CFA4-TASKSTORE-PG-001.md`, `crates/store/README.md`, Gazda #1705.
> **Módszer:** a tervet, a store crate fájllistáját és README-jét, a tesztek nevét, a PR-okat és az issue-kat olvastam. Tesztet nem futtattam. Ahol csak a teszt nevéből következtetek, jelzem.

## 1. Röviden

A PostgreSQL-réteg magja **már a CFA4 mainben van**, és több, mint amit a memória jelez: `cfa4-store` (pool, migrációk, `cfa4-db-setup`, `db.toml`, szerepkör), a `tasks` séma v1–v6 (timestamptz, schedule, checkpoint, estimate, run_history, outbox + Canonical Envelope, LISTEN/NOTIFY, session_task), az `ai` és `cache` séma, és a motor író naplója (`TaskJournal`). Az utolsó PG-s main commit 2026-11-23-án volt.

**Ami miatt „nem készül el végre”:**
1. A store tesztjei a **mainen CI-ben soha nem futnak**. A javítás a #1865, ami zöld a saját fején, de **ütközik a mainnel** (`mergeable_state: dirty`), és nincs Gazda-kötegben.
2. A motor **nem az adatbázisból ütemez**. A PG ma csak feljegyzés (`tasks.session_task`), a sort a memória viszi. A terv „közös tartós sor” célja és a PG-3 kapu ettől nyitott.
3. A terv PG-2 kapuját jelentő tesztkészlet **részben hiányzik** (leölés minden tranzakciós ponton, bérletlejárat, DB-újraindítás, nyári időszámítás, mért RTO).
4. A `registry` (PG-K) és az `mi` + pgvector (PG-4 a terv szerint) **meg sem kezdődött**.
5. **Senki nem dolgozik rajta most** (lásd 4. pont).

## 2. Kész és hiányzó lista (a terv §9 fázisai szerint)

| Fázis / elem | Állapot | Bizonyíték |
|---|---|---|
| PG-0 terv, ADR, döntések P1–P17, D-1…D-8, D-14 | **Kész** | CFA4 #1386, #1553 beolvadt |
| PG-1 `cfa4-store` crate (L5), pool, migrációk oda-vissza, hibakódok | **Kész** (főágban) | #1511 beolvadt; `lib.rs`, `migrate.rs` |
| PG-1 `cfa4-db-setup` (idempotens), `db.toml` (D-2), peer-leképezés (D-1), `cfa4_login` | **Kész kódban** | `setup.rs`, `dbtoml.rs`, `role.rs`, `tests/setup_idempotent.rs` |
| PG-1 kapu 1: valódi PostgreSQL 18 CI, nem `skipped` | **NYITOTT** | main `ci-linux.yml`-ben nincs store/postgres job; #1865 nyitott, ütközik |
| PG-1 kapu 5: DB nélküli út teszt | Kész (név alapján) | `without_a_database_the_memory_queue_still_runs`, `MemoryTaskStore` |
| PG-2 `timestamptz` (v3), schedule/checkpoint/estimate/run_history (v4) | **Kész** | #1629 |
| PG-2 outbox, Canonical Envelope, UUIDv7 `event_id`, LISTEN/NOTIFY (v5; D-3) | **Kész** | #1716 |
| PG-2 **D-5: `text` id → `uuid`** | **NYITOTT, István 2026-11-23 elhalasztotta** | README: „tasks schema still has text ids”; #1630 megjegyzés |
| PG-2 kapu: leölés minden tranzakciós ponton, bérletlejárat, DB-újraindítás futó feladat közben, ütemezés (elmaradt, időzóna, DST), mért RTO ≤ 1 perc | **Részben** | Megvan név szerint: kétszeri indítás (`two_schedulers_…`), folytatás ellenőrzőpontról, relay at-least-once, két relay ütközése. **Névszerint nem találtam:** kill minden ponton, bérletlejárat, DB-restart, DST/időzóna, RTO-mérés |
| Motorbekötés: író napló (`TaskJournal`, `tasks.session_task`, `cfa4-cli serve`, `--no-db`) | **Kész** (a #1766 „PG-4” név ütközik a terv PG-4-ével, lásd 5.) | #1766 beolvadt 2026-11-23 |
| **DB-vezérelt ütemezés** (a `TaskBackend`-et a motor ténylegesen használja; P14: DB nincs → memóriasor; futás közben nincs átállás, R5) | **NYITOTT** | README: „DB-driven scheduling … not wired”; a TaskBackend csak tesztben/sablonban él |
| Qt Task Manager valós adat (`tasks.list/check/decide`) | Kész motoroldalon (ACS-6 #1471 lezárva), PG-ből még nem | #1471 |
| PG-3 `ai` és `cache` séma (`ai.job`, `ai.model`, `ai.model_use`, `ai.license_acceptance`, `cache.entry`) | **Séma kész** | #1556 beolvadt |
| PG-3 kapu: újraindítás után nincs elveszett/kétszer indult job; licencelfogadás és jobállapot a DB-ben | **NYITOTT** (az `ai.job`-ot nem használja senki; `cfa4-ai-jobs` nincs) | AI-oldali crate-lista, README |
| PG-K `registry` séma (KDN-17; D-7, D-8 eldöntve) | **Nincs elkezdve** | nincs `registry` a `crates/store/src`-ben |
| PG-4 (terv) `mi` séma + pgvector (`pgvector` crate, `CREATE EXTENSION vector`, halfvec/HNSW, `mi.face_consent`) | **Nincs elkezdve.** Csak a DB-mentes `cfa4-mi` mag készül | #1846 (L2 crate, nincs DB) nyitott, a #1913 kötegben |
| §5.2 D-4: `.deb` `postinst` / `pkexec` felajánlás a beállító lépéshez | **Nem találtam** | nincs bizonyíték a README-ben |
| §6 egy belépési pont `cfa4-db-setup migrate` (audit → files → backlot → Rust) | **Nem találtam** | a README csak a store saját migrációját írja |
| §5.6 mentés/visszaállítás (napi `pg_dump`, RTO 30 perc), §5.7 főverzió-váltás próba | **NYITOTT** | nincs kód/teszt |
| §5.5 ACS-keret: `shared_buffers`, `maintenance_work_mem`, 16/32 GB-os mérés | **NYITOTT** (tulajdonosi mérés: `run-minspec.sh`) | terv §15 6. |
| BacklotHub-séma (`backlot`, `cfa4_audit`) | Folyik a saját szálán: AU-1/2/3, PM-1/2 beolvadt | #1620, #1636, #1673, #1679 |

## 3. Függőségek és blokkolók

1. **CI-kapu (#1865).** A terv szerint (P15, §13 első kockázat) a store átvétele csak akkor teljes, ha a PG 18-as CI ténylegesen lefut. A #1865 fején a `PostgreSQL 18 store tests` és a `cfa4-db-setup idempotence` is `success`, de a PR **ütközik a mainnel** (valószínűleg `ci-linux.yml`, `check-linux-amd64.sh`; a main azóta 25+ Gazda-köteggel mozgott). Rebase kell, amit a PR szerzője (István, Freebuff-munkamenet) tud megtenni. A `rust-store-db-setup` tulajdonosi döntés (2026-11-26) szerint az első zöld futás után kerülhet a gate `needs` listájára: ez egy kis utókövető PR.
2. **A PG-2 kapu tesztjei** nélkül a PG-2 hivatalosan nem zárható, és erre épül a DB-vezérelt ütemezés biztonsága (I1, I3, R5).
3. **DB-vezérelt ütemezés** érinti a `cfa4-tasks`-t és a motor `task_host.rs`-t. Ugyanezt érinti a **#1584 (ACS-8, draft)**, ezért a sorrend a #1705 szerint: ami a `cfa4-tasks`-ot érinti, előbb, a #1584 utána rebase-szel.
4. **D-5 (UUIDv7).** Az ütemezés bekötése előtt érdemes eldönteni, mert a motor szöveges id-ket ad (`export-1`), és a migráció nehezebb, ha már a DB a sor. István 2026-11-23-án halasztotta, ez most felülvizsgálandó.
5. **`ai.model*` átfedés.** A modellkezelő-sor MM-F2b lépése („PG `ai.model*` táblák”) ugyanazt a sémát érinti, ami a **CFA4 `cfa4-store`-jában már megvan** (PG-3, D-7: egyetlen modellnyilvántartás). Az MM-F2b-t ezért a CFA4 store `ai` sémájára kell építeni (új migrációs lépés), nem külön táblákat készíteni az AI-repóban. Az AI-repó `crates/store` és `crates/tasks` régi másolatot tartalmaz: szétcsúszás kockázata.
6. **`mi` + pgvector (terv PG-4).** Előfeltétel a terv szerint: AI-F4 kapu, Qt6-átállás és egui-eltávolítás, PG-3 kész. A 2026-11-27-i döntés (az egui nem akadály a Qt6 AI felületnek) **nem mondja ki, hogy a `mi` séma is előrehozható**. A MEDIA-INTELLIGENCE-001 FINAL 2.0 már a repóban van (#1558), ez a terv „[nyitott] 1.” pontját lezárja, de az `mi` sémát újra össze kell vetni vele a kezdés előtt (terv §13).
7. **Rendszerfüggőségek:** `postgresql-18-pgvector` csomag és superuser a `CREATE EXTENSION vector`-hoz (beállító lépés teszi, nem az app); a `.deb` Recommends módosítása.

## 4. Ki dolgozik rajta?

| Mi | Ki / hol | Állapot |
|---|---|---|
| P15 CI (#1865) | István, Freebuff (Buffy) munkamenet, `p15/postgres-store-ci`, utolsó aktivitás 2026-11-27 18:12 UTC | Nyitott, zöld, **ütközik**; Gazda-issue: #1866 (nincs kötegben) |
| A korábbi PG-szál („Build PostgreSQL layer…”) | Lezárva 2026-11-23 | Kész (PG-3, PG-2, journal) |
| AI/modellkezelő szál („Folytasd az AI fejlesztést összehangoltan”) | Review-ready; vár az AI #63 beolvadására, utána MM-F2b (PG-táblák) | Nem PG-kód most |
| `cfa4-mi` (#1846, MI-F1.1) | Másik projekt/szál (Media Intelligence), Gazda-köteg #1913 | Nincs DB-rész |
| Nyitott PG-ágak | Csak `p15/postgres-store-ci`; az AI-repó `cursor/pg-1-cfa4-store-61cb` ága 2026-11-15 óta áll | — |
| Assignee | Egyik PG-issue-n sincs releváns (a #1767 rajtad, de a PR már bent van) | — |

**Következtetés:** a PG-n most aktívan dolgozó szál nincs; egyetlen mozgó elem a #1865, és az is az ütközés miatt áll.

## 5. Javasolt előrehozott sorrend

Jelölés: **fejlesztés** = PR-ok, **beolvasztás** = a Gazda #1705-ben rögzítendő sorrend (állandó szabály: minden új PR bekerül oda). Tervszabály: **minden fázis külön kódolási engedélyt igényel** (PG-001 fejléc), ezért minden lépés a te „mehet”-ed után indul.

| # | Lépés | Tartalom | Beolvasztás | Függ |
|---|---|---|---|---|
| **0** | **#1865 rebase és beolvasztás** | Ütközés feloldása a mainre; Gazda-köteg vagy külön. Nem új kód | **Első PG-s PR** (semmitől nem függ, mindenhez kell) | — |
| 1 | `rust-store-db-setup` blokkolóvá | A gate `needs` listájára, az első zöld futás után (2026-11-26-i tulajdonosi feltétel) | Rögtön a 0. után | 0 |
| 2 | **PG-B: a PG-2 kapu tesztjei** | Leölés minden tranzakciós ponton, bérletlejárat, DB-újraindítás futó feladat közben, ütemezés (elmaradt, időzóna, DST), RTO-mérés. Csak teszt, ahol hibát talál, ott javítás | A 0–1. után, a #1584 **előtt** | 0 |
| 3 | **D-5 döntés és migráció** (v7: `text`→`uuid`, egy lépés vissza) | Csak ha jóváhagyod, hogy felülvizsgáljuk a 2026-11-23-i halasztást | A 2. után, az ütemezés bekötése előtt | 2, István |
| 4 | **PG-C: DB-vezérelt ütemezés** | `TaskHost` a `TaskBackend`-en át: DB van → PG-sor, nincs → memóriasor, futás közben nincs átállás, „DB nem érhető el” állapot (R5, P14); a Qt Task Manager valós adata | A 3. után; **a `cfa4-tasks`-t érintő #1584 elé** (az utána rebase) | 2, 3 |
| 5 | **PG-D: PG-3 kapu** | Az `ai.job`/licencelfogadás tényleges használata; **MM-F2b a CFA4 store `ai` sémájára** (AI #63 után), nem párhuzamos táblák | Az AI #63 és a 4. után; MM-sor a #1705 D. része szerint | 4, AI #63 |
| 6 | **PG-E: üzemeltetés** | `cfa4-db-setup migrate` egy belépési pont; D-4 (`postinst`/`pkexec`); napi mentés és 30 perces RTO próba; főverzió-váltás próba; ACS-értékek mérése 16/32 GB-on (tulajdonosi teendő) | A 2. után bármikor, külön PR-okban | 0 |
| 7 | **PG-K `registry`** (KDN-17) | Sorozat/epizód/proxy tábla; JSON-oldal DB nélkül (D-8) | A 4. után | D-7/D-8 megvan; a Kdenlive-terv ütemezése |
| 8 | **`mi` + pgvector (terv PG-4)** | `mi.*` táblák, `pgvector` crate, modellenkénti HNSW, `face_consent`; előtte az `mi` újraegyeztetése a MI FINAL 2.0-val | Utolsó; a `cfa4-mi` (#1846, bent a #1913 kötegben) után | 4–5, István (egui-kapu), AI-F4 |

**Beolvasztási sorrend dióhéjban (Gazda #1705-be):** `#1865` → `rust-store-db-setup` blokkoló → PG-B tesztek → (D-5) → PG-C ütemezés → #1584 (rebase) → PG-D → PG-K → `mi`. A PG-E bármikor a PG-B után. Az AI-repó #61 → … → #63 sora ettől független; a PG-D csak a #63 után indul.

## 6. Döntések, amik tőled kellenek

1. **Mehet-e a 0–2. lépés** (a #1865 ütközésének feloldása, utókövető blokkolóvá tétel, PG-B tesztek)? Ez a legkisebb kockázatú, és a legtöbbet zárja le.
2. **D-5 (UUIDv7):** marad a halasztás, vagy az ütemezés (PG-C) elé hozzuk? Javaslatom: elé, mert még nincs felhasználói adat.
3. **A DB-vezérelt ütemezés (PG-C) indítási engedélye** és az, hogy a #1584 elé kerüljön.
4. **Az `mi` + pgvector előrehozható-e** az egui-eltávolítás előtt (a 2026-11-27-i döntés a Qt6 UI-ra vonatkozott), vagy marad a terv P2 szerinti kapu.

## 7. Amit nem tudtam ellenőrizni

- A tesztek eredményét nem futtattam; a „hiányzó” tesztek a fájlok függvényneveiből következnek, kisebb eltérés lehetséges.
- A D-4 (`postinst`/`pkexec`) és a `cfa4-db-setup migrate` hiányát a README és a fájllista alapján állítom, a teljes forrást nem olvastam végig.
- A #1865 ütközésének pontos fájlját nem vizsgáltam (a PR `dirty` állapotú).
- A Gazda #1705 törzse a #1766/#1629 sorokat még nyitottként mutatja; a 2026-11-27-i megjegyzés javítja. A #1512, #1557, #1630, #1717, #1767, #711 Gazda-issue-k nyitva maradtak, bár a PR-jaik bent vannak (lezárásuk a gazda dolga, a terv §12 10. pontja szerint).

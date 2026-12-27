# PG-C: DB-vezérelt ütemezés (a motor feladatsora a PostgreSQL-en)

Állapot: **v1.0 JÓVÁHAGYVA** (István, 2026-11-28; a terv md fájlban megy jóváhagyásra, nem PR-ben). Dátum: 2026-11-28.
Alap: `CFA4-DATA-PG-001-1.0.md` PG-2/D-5, `CFA4-TASKSTORE-PG-001`, István 2026-11-27 döntése (az ütemezés a #1584 elé kerül).

## 1. Mi van ma a mainen

- `cfa4-tasks` (L-alatti, szinkron): a `Queue`, `Manager`, `Monitor`, a szabályok. Itt van a `TaskJournal` (író napló).
- `cfa4-store` (L5, aszinkron): `TaskBackend` trait, `TaskStore` (PostgreSQL) és `MemoryTaskStore` (memória, ugyanazokkal a szabályokkal).
- `crates/engine/src/task_host.rs` (L4, szinkron): a `TaskHost` egy memóriabeli `Queue`-t tart; a PostgreSQL csak írás-mögötti naplóként tükrözi (`tasks.session_task`), az ütemező **nem olvas** belőle. A feladat-azonosítók munkamenet-egyediek (`export-1`).
- Kényszer: az `engine` (L4) nem függhet a `store`-tól (L5), és a szerkesztés/lejátszás nem várhat az adatbázisra (`AGENTS.md` §0).

## 2. Javasolt felépítés

**A. Szinkron `QueueBackend` trait a `cfa4-tasks`-ban** (ugyanazok a műveletek, mint a `TaskBackend`: submit, tick, renew, checkpoint, finish, cancel, pause, resume, reschedule, unblock, get). A `TaskHost` ezen keresztül dolgozik; a memóriabeli megvalósítás a mai `Queue` (viselkedés változatlan).

**B. Az L5 adapter** (`cfa4-store`, vagy a `cfa4-cli serve` kötőkódja): egy `DbQueue`, amely a szinkron traitet a `TaskStore`-ra képezi le, egy külön, saját tokio futtatókörnyezetű szálon; minden művelet rövid, időkorlátos (alap 2 s), és soha nem a UI/lejátszó szálon vár hosszan. Hiba/időtúllépés → a művelet hibával tér vissza, nem blokkol.

**C. Üzemmód indításkor, nincs váltás futás közben** (P14, R5):
- DB elérhető → a sor a PostgreSQL-ben él (több munkamenet közös sora, bérletek, újraindítás-túlélés).
- DB nincs → memóriasor, a mai viselkedés; a felületen látszik: „adatbázis nem érhető el, a sor csak ebben a munkamenetben él”.
- Futás közben a DB kiesése: az újonnan beküldött munka nem indul csendben másik módban; a futó feladatok folytatódnak (a bérlet lejártáig), a felület „DB nem érhető el” állapotot mutat, és újra kapcsolódik, ha a DB visszajön. Nincs csendes tartalék (István 2026-11-22).

**D. Azonosítók:** a motor UUIDv7-et ad (a D-5 migráció után a séma ezt várja); a „prefix-szám” azonosító megszűnik. A `session_task` napló szöveges marad.

**E. Felület:** a Qt6 Feladatkezelő a `TaskHost::to_json`-on át kapja az adatot; DB módban a közös sor tartalmát (más munkamenet feladatai is látszanak, csak olvasható).

## 3. Lépések (külön PR-ok, mindegyik a mainről, nem épül egymásra)

1. `QueueBackend` trait + memóriás megvalósítás + a `TaskHost` átállítása rá (viselkedés változatlan, tesztek ugyanazok).
2. `DbQueue` adapter + üzemmód-választás + „DB nem érhető el” állapot + tesztek (DB nélkül, DB leállítása közben).
3. UUIDv7 azonosítók a motorban + az exportsor/AI-feladatok átállítása.
4. Qt6 Feladatkezelő valódi adattal.

## 4. Döntések (István, 2026-11-28, mind elfogadva)

1. **A+B szerkezet jóváhagyva**: szinkron `QueueBackend` trait a `cfa4-tasks`-ban, aszinkron PG-adapter az L5-ben. A `TaskHost` nem lesz aszinkron.
2. **Futás közbeni DB-kiesés**: a fenti viselkedés jó (futók mennek a bérlet lejártáig, új munka nem indul csendben másik módban, látható állapot); összhangban a 2026-11-22-i „nincs csendes tartalék” döntéssel.
3. **Közös sor** több munkamenet között: a 2. lépésben (az 1. lépés csak a trait és a memóriás megvalósítás).
4. **UUIDv7 forrása**: a szál ellenőrzi a workspace-t; a `uuid` crate (1.26.1) már szerepel a `Cargo.lock`-ban, a 3. lépés előtt ellenőrzöm, hogy a workspace-függőség és a `cargo deny` engedi-e a `v7` feature-t.

## 5. Amit nem tudok / nem ellenőriztem

- A #1584 pontos tartalmát nem néztem végig, csak azt, hogy a `cfa4-tasks`-ot érinti; az ütközést a 1. lépés előtt ellenőrzöm.
- A valódi UI-oldali hívóhelyek (export, AI-feladatok) számát még nem számoltam meg.
- A mért RTO és a közös sor terhelése referenciagépen nincs mérve.

# ADR 0017 – Kimenet-költségvetés és munkanapló az MCP/asszisztens felé (CFA4-APP-CONTEXT-MODE-001)

**Dátum:** 2026-11-28 · **Állapot:** elfogadva (a tulajdonos, `ubuntuokos`, 2026-11-28; a [terv](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-APP-CONTEXT-MODE-001.md) D1–D9) ·
**Érintett rész:** `crates/automation` (MCP), új `crates/ctx` (C1), később `crates/store` és a Qt6 Események panel (C2–C3).
Ez az ADR kódot nem változtat; a fázisok a tervben vannak, a C0 után a C1 csak a mérés igazolásával indul.

## Háttér

Az MCP- és vezérlőcsatornán át a CFA4-et külső agentek és (később) a helyi MI-asszisztens hajtják. A nagy
eszközkimenet (projekt- és idővonal-JSON, export- és QC-napló) elfogyasztja a modell kontextusát, különösen a
helyi, kis kontextusablakú modellnél. A `mksglu/context-mode` projekt ezt kezeli, de **Elastic License 2.0**
alatt áll (`LICENSE`, `package.json`: `Elastic-2.0`), amely nem GPL-3.0-or-later-kompatibilis.

## Döntés

1. **Licenc:** a donor kódja, szövege és tesztadata nem kerül a CFA4-be, és nem függőség. Csak az elvek
   valósulnak meg, saját, tiszta Rust-kóddal; a donor forrását a megvalósításhoz nem olvassuk
   (`docs/rules/platform.md`, `docs/licensing.md`). A kódfuttató homokozó (`ctx_execute`) megfelelője **nem készül**.
2. **Hatókör (D1):** először mérés (C0). A kimenet-költségvetés (C1) csak akkor, ha a C0 igazolja. A tartós napló
   (C2, C3) a Qt6-felület befejezése után. Az ellenőrzőpont/folytatás (C4) az E1, E3 és AI F6 után, külön tervvel.
3. **Hely (C1):** a költségvetés a szállítási rétegben él (`crates/automation`, L5), a tiszta logika az új
   `cfa4-ctx` crate-ben (L2, adatbázis és I/O nélkül). A motor eredményét nem változtatja: a Qt UI és a CLI
   a teljes adatot kapja. A teljes tartalom az MCP-folyamat memóriájában marad `ctx://` hivatkozás mögött
   (MCP resource, lapozással). Alapból **ki van kapcsolva**, `--budget` kapcsolóval vagy paraméterrel kapcsolható be.
4. **„Minden parancs” szabály (D6):** a C1 handle-visszakeresése az MCP-folyamat helyi állapota, nem engine-parancs.
   Ez **dokumentált kivétel** a `CLAUDE.md` szabálya alól. A C2 már engine-parancsokat ad (`ctx.search`, `ctx.get`,
   `ctx.stats`, `ctx.purge`, `ctx.retention.set`).
5. **Réteghatár (C2):** a motor (L4) nem függ a `cfa4-store`-tól (L5). A `CtxBackend` trait a `cfa4-ctx`-ben
   van, a PostgreSQL- és a memória-megvalósítás a `cfa4-store`-ban, a bekötés az `apps/cfa4-cli`-ben
   (a `TaskJournal`/`set_journal` mintájára).
6. **Tároló (C2):** saját `ctx` séma és saját fájltároló. **Nem a `cache` séma**: az LRU-val töröl
   (`cache::evict_to`), és renderelt köztes tartalomra való. Sémaszabályok: egy migrációs eszköz,
   nincs idegen kulcs más sémára, UUIDv7 és `timestamptz`, `cfa4_owner_ctx`/`cfa4_app_ctx` szerepek,
   az alkalmazásszerep nem végez DDL-t, a kiterjesztéseket a `cfa4-db-setup` hozza létre.
7. **Mentés és megőrzés (D4, D9):** alapból 30 nap és projekttörlésig. A `ctx` séma alapból **kimarad** a napi
   külső mentésből (tartalmi titok kerülhet bele; eltérés a DATA-PG D-14 mintától: a `ctx` nem származtatott
   és nem újraépíthető). Felhasználói beállítással bekapcsolható.
8. **Biztonság:** a visszakeresett tartalom adat, nem utasítás; az MCP-kimenetben jelölt; nyers SQL-t az agent nem
   adhat át; a redaktor fail-closed, a méretkorlát fail-open (hiba esetén az eredeti válasz megy). Felhős modell
   felé a `ctx` nem küld semmit (D5).
9. **Átfedések (D9, `docs/coordination.md` §2.8):** a `ctx` nem módosítja a `CFA4-DATA-PG-001` és a
   `CFA4-MEDIA-INTELLIGENCE-001` szövegét. A [javaslatot](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-APP-CONTEXT-MODE-001.md) a tulajdonos `.md` fájlban jóváhagyta (2026-11-29), azért került a repóba; az átvezetésről
   a tulajdonos és a gazda dönt; a döntés a `docs/coordination-log.md`-be kerül, és a C2 addig nem indul.
   A magyar keresési minőséget a MI magyar benchmarkja (DEV-17) dönti el; a `ctx` addig `simple` + `pg_trgm`.

## Következmények

- A C1 PostgreSQL, motor- és Qt-módosítás nélkül mehet, és bármely külső agentnek segít, amely a `cfa4-cli mcp`-t használja.
- A donor 99,4 %-os megtakarítása nálunk nem várható (az a kódfuttatásból és a hook-átirányításból jön). A saját
  mérés a mérce: [`docs/audit/CTX-C0-MEASUREMENTS-2026-11-28.md`](../audit/CTX-C0-MEASUREMENTS-2026-11-28.md).
- Ha a felhasználó agentjében már fut a donor pluginja (a felhasználó saját telepítése), a két réteg nem kapcsolható
  egyszerre; ezt a dokumentáció jelzi (a CFA4 a pluginra nem épít és nem szállítja).

## Kapcsolódó dokumentumok

- [`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-APP-CONTEXT-MODE-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-APP-CONTEXT-MODE-001.md) – a terv
- [`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-DATA-PG-001-1.0.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-DATA-PG-001-1.0.md), [`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-MEDIA-INTELLIGENCE-001-FINAL-2.0.md)
- [ADR 0006](ADR-0006-backlothub-postgresql.md), [ADR 0018 (audit)](ADR-0018-cfa4-audit.md), [`docs/agents.md`](../agents.md)

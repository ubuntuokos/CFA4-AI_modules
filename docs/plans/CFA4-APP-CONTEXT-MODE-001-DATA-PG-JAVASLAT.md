# CFA4-APP-CONTEXT-MODE-001 – javaslat a CFA4-DATA-PG-001 módosítására (C0)

> **Állapot:** a tulajdonos (`ubuntuokos`) `.md` fájlban jóváhagyta, 2026-11-29; véglegesítve. A DATA-PG átvezetéséről a tulajdonos és a gazda még dönt.
> A `CFA4-DATA-PG-001` és a `CFA4-MEDIA-INTELLIGENCE-001` szövegét ez a fájl nem módosítja. A tulajdonos és a gazda
> együtt dönt (`docs/coordination.md` §2.8). **Már elfogadott, a javaslattól független:** a terv D4 döntése (30 napos megőrzés, a `ctx` kimarad a napi mentésből; 2026-11-28).
> **Terv:** [`CFA4-APP-CONTEXT-MODE-001-1.0.md`](CFA4-APP-CONTEXT-MODE-001-1.0.md) · **ADR:** [ADR 0017](../adr/ADR-0017-context-budget.md)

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

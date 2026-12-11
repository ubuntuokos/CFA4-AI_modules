# CFA4-APP-CONTEXT-MODE-001 – C0 mérési jegyzőkönyv (2026-11-28)

**Terv:** [`CFA4-APP-CONTEXT-MODE-001-1.0.md`](../plans/CFA4-APP-CONTEXT-MODE-001-1.0.md) §7 · **ADR:** [ADR 0017](../adr/ADR-0017-context-budget.md)
**Kérdés:** mekkora az a kimenet, amelyet a CFA4 parancsai ma egy agentnek visszaadnak, és megéri-e a C1 (kimenet-költségvetés)?

## 1. Módszer és korlátok

- **Kód:** `main` `4e6f9b0b`, `cargo build -p cfa4-cli` (dev profil). Gép: felhős tároló, 4 mag, 16 GB RAM, **nem a referenciagép**.
- **Mérés:** `cfa4-cli --demo run <script.jsonl>` és `cfa4-cli commands --json`. A szám a kimenet **bájtja** (egy JSON-sor a `run` kimenetében, tömör JSON). Becsült token: bájt/4 (alsó becslés; JSON-nál a valós érték gyakran több). A becslés nem mért tokenizálás.
- **Szintetikus projekt:** a demo projektbe N klip egy `timeline.place` hívással (`items` a 6 demo médiából ismétlődve, V1 sáv), utána a lekérdezések.
- **Nem mértem:** az MCP stdio-burkolat többletét (a `sequence_inspect` és a `doc_inspect` tool ugyanezeket az adatokat adja, kisebb nem lehet); valós, hosszú exportnaplót és QC-jelentést; lejátszás- és render-képkockaidőt; PostgreSQL 18-at (a próba PG 18-on ismétlendő, még nem futott); a `mcp` mód tényleges tool-eredményeit. Ezek a C2 előfeltételei maradnak.

## 2. Eredmények

| Lekérdezés | Projekt | Bájt | ≈ token (bájt/4) |
|---|---|---|---|
| `project.inspect` | demo | 1 488 | 370 |
| `sequence.inspect` | demo (6 klip) | 22 197 | 5 500 |
| `sequence.inspect` | 50 klip | 108 281 | 27 000 |
| `sequence.inspect` | 200 klip | 416 531 | 104 000 |
| `sequence.inspect` | 600 klip | 1 241 041 | 310 000 |
| `effects.list` (szűrő nélkül) | – | 94 299 | 23 600 |
| `commands --json` (874 parancs, szűrő nélkül; az MCP `command_list`/`cfa4://commands` ugyanezt adja) | – | 271 508 | 67 900 |
| `cfa4-cli inspect` (formázott JSON: projekt + idővonal) | demo | 55 256 | 13 800 |
| `events.list`, `export.queue.list` (üres) | – | 106 | 27 |

- **Növekedés:** kb. 2 KB / klip (a 200 és 600 klipes pont alapján: 2,1 és 2,07 KB).
- **2000 klip:** a folyamatot az OOM-killer leállította (`exit 137`; a tároló 16 GB-ja közös, dev-build). Ez megfigyelés, nem elemzett hiba; külön vizsgálatot érdemel (a never-crash szabály, `docs/rules/never-crash.md` §0).

## 3. Mit mutat

1. **A probléma valós.** Már a 6 klipes demo idővonala 5 500 token (becsülten), egy 200 klipes projekté 100 000 fölött. Egy 8–32 ezer tokenes ablakú helyi modellnél (**feltételezés, a modell még nincs kiválasztva**) ez egyetlen hívással betelik.
2. **A parancskatalógus is nagy.** Az 874 parancs szűrő nélkül 68 ezer token. A `command_list` tool `filter` és `enabled_only` paramétere ezt mérsékli, de alapértelmezésben a teljes lista jön.
3. **Vetítési paraméter alig van.** A `describe` szerint a `sequence.inspect` csak `item`-et, a `project.inspect` semmit nem fogad; az `effects.list` `kind`/`folder`/`detail`, az `events.list` `level`/`since` paramétert kapott. A `fields`/`range`/`limit`/`offset` nincs sehol. Ez a terv §4.2 (C1b) hatókörét igazolja.
4. **Döntés a D1 kapuhoz:** a C1 (általános kimenet-költségvetés az `automation`-ben) **indokolt**, és a C1b (típusos vetítés és lapozás az inspect-parancsokon) várhatóan nagyobb hatású. A tényleges megtakarítást a C1 saját előtte/utána jegyzőkönyve méri; a donor számait nem vesszük át.

## 4. Nyitott a C2 előtt

| Mérés | Állapot |
|---|---|
| Valós export- és QC-napló mérete (`cfa4-cli export`, `qc`) | nem mért; médiafájl kell hozzá, a fixture-ök generálása a `docs/testing.md` szerint |
| PostgreSQL 18, UTF-8: `simple` konfig és `pg_trgm`/`unaccent` a ctx-naplón | nem mért, **PG 18-on végzendő** (eldobható PG 18-as klaszteren, a C2 első lépése) |
| Lejátszás- és render-képkockaidő a naplóírás alatt | nem mért; referenciagép kell (`docs/development/reference-machine.md`) |
| A 2000 klipes OOM oka | nem vizsgált |

## 5. Reprodukció

```sh
cargo build -p cfa4-cli
python3 - 200 > s200.jsonl   # {"id":"timeline.place","params":{"items":[5,6,7,8,9,10,…],"track":"V1","time":0}}, majd {"id":"sequence.inspect","params":{}}
cfa4-cli --demo run s200.jsonl | python3 -c 'import sys,json; [print(json.loads(l)["id"], len(l)) for l in sys.stdin]'
cfa4-cli commands --json | wc -c
```

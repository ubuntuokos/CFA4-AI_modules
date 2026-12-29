# ADR 0030 – Tartós WorkPlan-futás a `tasks` sémában, állapotalapú egyeztetéssel

**Állapot:** ELFOGADVA (István, 2026-12-29: „jóváhagyom véglegesítsd és mehet”).
**Terv:** [`CFA4-DONOR-UPSTASH-WORKFLOW-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-DONOR-UPSTASH-WORKFLOW-001.md) 3–5. fejezet.

## 1. Döntés

1. A futás tartós helye a `tasks.workplan_run` és a `tasks.workplan_step` tábla, nem a `tasks.task.doc` (azt a sor minden változásnál a `Task` sorosításával írja felül).
2. A tárolás új L5 crate-be kerül (`cfa4-workforce-store`); a `cfa4-workforce` adatbázis nélkül marad.
3. A futás **állapot alapján** halad: a feladattábla a végrehajtás igazsága, az esemény és a `NOTIFY` csak ébresztés. A kritikus események a `tasks.outbox`-ba kerülnek ugyanabban a tranzakcióban.
4. Lépés akkor kész, ha a feladata `Succeeded`, van eredmény-hivatkozása, és a hash egyezik.
5. Ütemező egyedül a `cfa4-tasks`; nincs második motor, busz vagy adatbázis.

## 2. Következmények

- A W1 fázis `tasks` migrációt ad, mindkét repóban azonos tartalommal.
- Az Event Fabric nem előfeltétel.

# ADR 0031 – Futás verziórögzítése; nincs automatikus állapotmigráció

**Állapot:** ELFOGADVA (István, 2026-12-29: „jóváhagyom véglegesítsd és mehet”).
**Terv:** [`CFA4-DONOR-UPSTASH-WORKFLOW-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-DONOR-UPSTASH-WORKFLOW-001.md) 5.3.

## 1. Döntés

1. A futás a teljes befagyasztott `WorkPlan/v1`-et és futási profilt (`cfa4.workplan-run-profile/v1`) tárolja, a hash-eikkel. A `WorkPlan/v1` szerződés nem változik.
2. A futási állapot sémaverziót visel (`state_schema`, ma 1). Ismeretlen verziót az olvasó elutasít (`WF_VERSION`). A 2. verziótól az alkalmazás az N és N−1 sémát olvassa.
3. Automatikus állapotmigráció nincs. Migráció csak megnevezett, tesztelt függvény, előtte ellenőrzés, utána audit-bejegyzés.
4. Ha egy futás nem fejezhető be a rögzített definícióval: `RECOVERY_REQUIRED`, a felhasználó dönt.

## 2. Következmények

- A `DirectorRunState` sorosítható; a halmazai rendezettek, ezért a mentett alak determinisztikus.
- A mentett állapot korlátos (1 MiB), a beolvasás ellenséges bemenetként kezeli.

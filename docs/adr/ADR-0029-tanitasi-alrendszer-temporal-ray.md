# ADR 0029 – Temporal és Ray a tanítási alrendszerben

**Dátum:** 2026-12-26 · **Állapot:** JÓVÁHAGYVA, VÉGLEGES (tulajdonosi jóváhagyás: 2026-12-26, „jóváhagyom”). A 20.3 pont `BLOCKER / HUMAN DECISION REQUIRED` állapota feloldva. Ez a dokumentum nem implementációs engedély (R1.1, R1.14a/b/d).
**Terv:** [`CFA4-AI-FERMION-RUNTIME-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI-FERMION-RUNTIME-001.md) (CFA4-Plans, FINAL 1.7): II. rész 20. fejezet; IV. rész 20.3. A tervek egyedül a `CFA4-Plans` tárolóban vannak; más tárolóban nincs terv.
**Alapdöntések:** FD-PAR-5b, FD-TRAIN-1 (Igen), FD-TRAIN-3, FD-TRAIN-4, FD-TRAIN-8, FD-TRAIN-9 (mind 2026-12-26)
**Érintett rész:** a tanítási alrendszer worker-folyamata (Temporal kliens, Ray kliens), a PostgreSQL `temporal` sémája, a `cfa4-ai-jobs` / `cfa4-tasks` megfeleltetés. Ez az ADR kódot nem változtat.
**Számozás:** az ADR-0001…ADR-0028 a CFA4-sdk és a CFA4-AI_modules ADR-jei. A 0029 a következő szabad szám; a jóváhagyás után a kivitelező repó `docs/adr/` könyvtárába kerül.

## Háttér

A tulajdonos FD-PAR-5 döntése (2026-12-26) a javaslattól eltérve Ray és/vagy Temporal bevezetését kérte. Az FD-PAR-5b pontosítás és az FD-TRAIN-1 döntés rögzítette: **mindkettő**, de csak a **tanítási alrendszerben**, **külön ADR-rel**; a CFA4 alapvezérlése nem vált. Ez az ADR az a külön ADR.

A jóváhagyott CFA4-architektúra szerint (WORKFORCE 42 és 5. fejezet, 19.9, 19.13, FD-PAR-5) nincs második feladatsor, nincs párhuzamos tartós workflow-authority, nincs második esemény- vagy ingest-rendszer; egy scheduler van (`cfa4-tasks` + `cfa4-ai-admission`); a PostgreSQL az egyetlen adatbázis; a központi vezérlés Rust-alapú. A 20. fejezet ezért a Temporal és a Ray négy pillérét (Temporal, Ray Core, Ray Train, Ray Tune) a tanítási réteg alá helyezi, és 20.3-ban `BLOCKER / HUMAN DECISION REQUIRED` jelzést kap.

Az ADR célja, hogy ezt az ütközést feloldja: a Temporal és a Ray használható legyen a tanításhoz, de a CFA4-ben ne keletkezzen második ütemező, második állapot-authority, második adatbázis és második erőforrás-authority.

## Döntés

1. **Hatókör (D-1).** A Temporal, a Ray Core, a Ray Train V2 és a Ray Tune kizárólag a tanítási alrendszer **belső függősége**. A CFA4 alapvezérlése nem használja őket, és nem függ tőlük. A CFA4 alapfunkciói a Temporal és a Ray kikapcsolásával is működnek (AC-TRAIN-16). A Ray Train V2 az elsődleges cél; a V1 API-ra új fejlesztés nem épül.
2. **Egyetlen ütemező és erőforrás-authority (D-2).** A tanítási feladatot a `cfa4-tasks` + `cfa4-ai-admission` (K1 keret, `crates/tasks/src/budget.rs`) engedélyezi és foglalja. A Temporal nem indít CFA4-feladatot, nem ütemez, nem dönt engedélyről. A Ray nem dönt erőforrásról: a Ray placement group csak a megkapott erőforrás-borítékon (resource envelope) belül oszt ki, és a borítékon kívüli GPU-t nem használhatja. A Ray nem rendelkezik host-szintű erőforrás fölött (FD-TRAIN-3).
3. **Egyetlen állapot- és engedélyforrás a CFA4 felé (D-3).** A CFA4 felé a `CFA4 WorkPlan/v1`, a `cfa4-ai-jobs` fázisai és a PostgreSQL az egyetlen állapot- és engedélyforrás. A Temporal csak a tanítási workflow **belső** tartósságát adja (visszatérés, retry, időzítő, activity-állapot). A Temporal-history nem authority: ha a kettő eltér, a WorkPlan állapota a mérvadó. Az állapotszinkron a `cfa4-ai-jobs` fázisíróján át történik, nem közvetlen adatbázis-írással (FD-TRAIN-4).
4. **Temporal tár (D-4).** A Temporal tartós tára ugyanabban a PostgreSQL-ben, külön `temporal` sémában van. Nincs új adatbázismotor és nincs második PostgreSQL. A Temporal külön adatbázis-szerepkört kap, amelynek joga csak a `temporal` sémára van; a `tasks`, `ai` és `cfa4_audit` sémákhoz nem nyúl. A séma és a szerepkör létrehozása migrációs javaslattal történik (FD-TRAIN-8).
5. **Folyamat- és hálózati izoláció (D-5).** A Temporal kliens és a Ray kliens/worker külön, sandboxolt worker-folyamatban fut (a `cfa4-sandbox` profil és a `human_only` szabály, R5.12 érintetlen). A Ray cluster a tanítási feladathoz rövid életű és helyi; a feladat végén, megszakításakor vagy hibájakor leáll. A Ray dashboard és minden más bejövő port alapból tiltott. A felhőhasználat alapból tiltott. A worker nem kap korlátlan hozzáférést a fájlrendszerhez (20.10).
6. **Belépési pont (D-6).** A tanítási feladatot csak a `cfa4-ai-jobs` indítja, a `cfa4-tasks` jóváhagyott foglalásával és az engedély és költségkeret ellenőrzése után (AC-TRAIN-18). A Qt6 GUI és a CFA4 API soha nem beszél közvetlenül a Temporal-lal vagy a Ray-jel; a GUI a Ray workereket és a Temporal workflow-t nem vezérli közvetlenül (20.9).
7. **Visszaírás, eredmény, audit (D-7).** Minden állapotváltozás, metrika, checkpoint és modell-artefaktum a `cfa4-ai-jobs` / WorkPlan útvonalon és a CFA4 API-n keresztül íródik. A modell regisztrációja a `cfa4-ai-models`-ben történik, artefakt-hivatkozással, SHA-256 hash-sel és `ProvenanceRecord`-dal; a regisztráció nem aktiválás (FD-TRAIN-7). Minden tanítási esemény a `cfa4_audit.event` hash-láncba kerül.
8. **Fail-closed és degradáció (D-8).** Ha a Temporal vagy a Ray nem indul, vagy elérhetetlen, a tanítási feladat nem indul, illetve megszakad, és állapota a WorkPlanban rögzül. Nincs olyan tartalék út, amely megkerüli a `cfa4-tasks` / `cfa4-ai-admission` engedélyt vagy a K1 keretet.
9. **Engedélyezési sorrend (D-9).** F0-ban ellenőrizni kell a Temporal és a Ray verzióját, licencét és Ubuntu 26.04 amd64 kompatibilitását; ezek jelenleg `UNVERIFIED`. F1 csak ezután és csak ennek az ADR-nek a tulajdonosi jóváhagyása után indul. A több-GPU-s és elosztott tanítás az NAI-6 `HOLD` alatt marad; a többgépes tanítás és az RL `HOLD` (FD-TRAIN-9).
10. **Nincs új authority és nincs új regiszter (D-10).** A Temporal nem ütemező, nem regisztrátor és nem policy engine; a Ray nem authority és nem regiszter. Nincs második regiszter, második MCP-réteg és második ütemező. A Temporal és a Ray belső fogalmai (workflow, activity, placement group, trial) nem jelennek meg új entitásként a CFA4 API-ban; csak a meglévő WorkPlan / `cfa4-ai-jobs` fogalmain keresztül érhetők el.
11. **Változás a jóváhagyott tervekben (D-11).** Ez az ADR a 20. fejezetet és az FD-PAR-5b / FD-TRAIN-1 döntést hajtja végre. A CFA4 alaparchitektúra (egy scheduler, egy adatbázis, Rust-alapú központi vezérlés) nem változik. A 19.9 és a 19.13 FD-PAR-5 sorának pontosítása változatlan: Ray és Temporal csak a tanítási alrendszerben, külön ADR-rel.
12. **Nem implementációs engedély (D-12).** Ez az ADR a jóváhagyás után sem engedélyez kódot, telepítést, letöltést vagy aktiválást. A kivitelezés a 20.11 szerinti F0–F6 kapukon és a NAI/MRM fázisokon megy át.

## Nem része

- A tanítási backendek (PyTorch-család, XGBoost) és a Python környezet; ezekről FD-TRAIN-5 dönt, és a NAI-001 Backend Registry külön szabálya vonatkozik rájuk.
- Az adatmodell és a migrációk tartalma (20.10); ez az ADR csak a `temporal` séma jogosultsági határát rögzíti.
- A Ray Tune optimalizálás keretei és algoritmusai (20.5, FD-TRAIN-10).
- A több-GPU-s, többgépes és RL tanítás (HOLD, FD-TRAIN-9).
- A Temporal és a Ray verzió-, licenc- és kompatibilitás-ellenőrzése; ez F0 feladata.

## Következmények

- **A 20.3 `BLOCKER` a jóváhagyással feloldva.** A 20. fejezet szövege a jelenlegi javaslat szerint érvényes; a 19.9 és 19.13 figyelmeztető bekezdése a döntésre hivatkozik.
- **A `cfa4-ai-jobs` kap egy tanítási workflow-adaptert**, amely a WorkPlan fázisokat Temporal activity-kké és a Temporal állapotot WorkPlan-állapottá képezi le. Ez a határ az egyetlen írási út a `temporal` séma felé.
- **A `temporal` séma és a hozzá tartozó DB-szerepkör** migrációs javaslatot igényel; a migráció a `tasks`, `ai`, `cfa4_audit` sémákat nem érinti.
- **A tanítási worker új, opcionális komponens marad.** Ha nincs telepítve, a CFA4 alapfunkciói változatlanok; a tanítási feladatok `HOLD` állapotban maradnak.
- **A donorportál és a Backend Registry kiegészül** a Temporal és a Ray sorával (verzió, licenc, forrás, hash), a 8. fejezet mintájára.
- **Kockázat:** ha a Temporal és a WorkPlan állapota eltér, a WorkPlan az authority. Ezt a fázisíró és az audit ellenőrzi; a Temporal-history csak bizonyíték.

## Megfelelési ellenőrzés

| Követelmény / döntés | Hogyan teljesül |
|---|---|
| FD-TRAIN-1, FD-PAR-5b | Temporal és Ray csak a tanítási alrendszerben; külön ADR (ez a dokumentum) |
| FD-TRAIN-3, AC-TRAIN-03 | A Ray csak a `cfa4-tasks` + `cfa4-ai-admission` engedélyével és a megkapott borítékon belül indít |
| FD-TRAIN-4 | A WorkPlan / `cfa4-ai-jobs` és a PostgreSQL az egyetlen állapotforrás; a Temporal csak belső tartósság |
| FD-TRAIN-8 | Nincs új adatbázis; a Temporal tára a PostgreSQL `temporal` sémája; új tábla csak migrációs javaslattal |
| AC-TRAIN-16 | A Temporal és a Ray kikapcsolásával a CFA4 alapfunkciói működnek; fail-closed a tanításra |
| 20.9 | A Qt6 GUI csak a CFA4 API-n át kommunikál; nem vezérli közvetlenül a Ray workereket és a Temporal workflow-t |
| 20.10, R5.12 | Sandboxolt worker, korlátozott fájlrendszer és hálózat, felhő alapból tiltva, audit a `cfa4_audit.event`-be |

## Tesztek (a 20.12 szerinti tesztcsoportokba)

| Teszt | Elvárt |
|---|---|
| Tanítási feladat indítása engedély nélkül | elutasítva; a Temporal és a Ray el sem indul |
| Ray placement group a borítékon kívüli GPU-val | elutasítva; a foglalás nem bővül |
| Temporal leállítása tanítás közben | a WorkPlan állapota konzisztens marad; a feladat megszakad vagy checkpointból folytatódik |
| Temporal és WorkPlan állapot eltérése | a WorkPlan az authority; audit-esemény keletkezik |
| A `temporal` DB-szerepkör írása a `tasks`, `ai`, `cfa4_audit` sémába | elutasítva |
| A Temporal és a Ray kikapcsolása | a CFA4 alapfunkciói működnek (AC-TRAIN-16) |
| GUI közvetlen Ray/Temporal hívása | nincs ilyen útvonal; a GUI csak a CFA4 API-t hívja |

## Nyitott pontok (`UNVERIFIED`)

- A Temporal és a Ray (Ray Core, Ray Train V2, Ray Tune) verziója, licencük és Ubuntu 26.04 amd64 kompatibilitása; F0 ellenőrzi.
- A `temporal` séma migrációs javaslata és a DB-szerepkör pontos joga; a kivitelezés F1 előtt készül.
- A Ray dashboard és a Temporal Web UI alapból tiltott; ettől eltérni csak külön döntéssel lehet.

## Jóváhagyás

A tulajdonos ezt az ADR-t 2026-12-26-án kifejezetten jóváhagyta („jóváhagyom”). Az állapot „JÓVÁHAGYVA, VÉGLEGES”; a 20.3, valamint a 19.9 / 19.13 `BLOCKER` jelzése feloldva, és erre az ADR-re hivatkozik. A fájl a kivitelező repó ADR-könyvtárába kerül. A jóváhagyás nem implementációs engedély.

## Hivatkozások

- [`CFA4-AI-FERMION-RUNTIME-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI-FERMION-RUNTIME-001.md) (CFA4-Plans, FINAL 1.7): II. rész 20.3, 20.9, 20.10, 20.11, 20.12, 20.13 (T-1, T-2), 20.14 (FD-TRAIN-1…10); III. rész 19.9, 19.13 (FD-PAR-5, FD-PAR-5b); IV. rész 20.3; V.1, V.3, V.5
- `CFA4-AI-TRAINING-OPTIMIZATION-001` (1.0 FINAL): a tervezet négy pillére
- WORKFORCE 42 és 5. fejezet: egy scheduler, egy adatbázis, nincs második workflow-authority
- ADR 0017 – Human-only parancsok (R5.12 `human_only` szabály)

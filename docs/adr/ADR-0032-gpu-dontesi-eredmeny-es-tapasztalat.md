# ADR 0032 – GPU-döntési eredmény, tapasztalat és jóváhagyott szabály

**Állapot:** ELFOGADVA (István, 2026-12-29: „jóváhagyom véglegesítsd és mehet”).
**Terv:** [`CFA4-DONOR-UPSTASH-WORKFLOW-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-DONOR-UPSTASH-WORKFLOW-001.md) 8. fejezet.

## 1. Döntés

1. A döntést továbbra is az MR-24 Execution Planner hozza, az erőforrást a `cfa4-tasks` adja. Nincs második döntéshozó vagy GPU-nyilvántartás.
2. Az eredmény és a felülvizsgálat csak hozzáfűzhető sorokban kerül az `ai` sémába (`decision_outcome`, `decision_review`).
3. A tapasztalat nézet, nem külön adattár; csak figyelmeztet.
4. Döntést csak ember által jóváhagyott (`human_only`), verziózott és visszavonható szabály változtathat; a szabály a planner bemenete, így azonos bemenet azonos döntést ad.
5. Ismeretlen mért érték `NULL`; másodperces telemetria nem tárolódik.

## 2. Következmények

- A G1 fázis az MR-23/MR-24 beolvadására vár.

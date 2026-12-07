# CFA4-DEV-NVIDIA-SKILLEVALUATOR-001 – D2: validációs motor (Tier 1)

> **Állapot:** megvalósítva a jóváhagyott FINAL 1.2 terv 6a.2 pontja szerint (István: „D2 mehet", 2026-12-07). Kód: `python/cfa4_devtools/skillqa/{frontmatter,validate}.py`, tesztek: `python/tests/test_skillqa_validate.py`.

    python -m cfa4_devtools.skillqa validate <könyvtár|id-előtag> [--mode quick|full|security|compat|revalidate] [--harness H] [--registry K] --json

- Könyvtár megadása esetén először importál (D1), az id (8–64 hex) a registry bejegyzése. Kimenet: a `cfa4.skillqa.result/1` borítékban `validation` (`cfa4.skillqa.validation/1`), `rules_version` = 1.
- Módok: `quick` = STR+META+FM; `full` = mind; `compat` = COMPAT+HAR; `revalidate` = `full` + összevetés az előző mentett futással (`previous.diff`); `security` = D3 (SkillSpector-adapter), addig `SCANNER_MISSING`.
- Hálózat, kulcs, GPU, Docker és modell nélkül fut; a skill soha nem fut le; a finding-szövegekbe skill-eredetű szöveg csak vezérlőkarakter-szűrve és rövidítve kerül.
- A `full` és `revalidate` futás eredménye hozzáfűződik a `validations.jsonl`-hez, és a `state.jsonl`-ba `validated` állapot kerül (csak nő). A jelentés formája és a `reports/` a D5 feladata.
- Frontmatter (D-Q1): saját szigorú részhalmaz-elemző (skalárok, `|`/`>` blokkok, egyszerű listák); minden más `FM_UNSUPPORTED`, soha nem találgat.
- Szabályok: STR001–008, META001–008, FM001–006, TECH001–006 (legfeljebb MEDIUM, nem blokkol), COMPAT001–004 (köztük a Conda-tilalom R5.6 és a GPU-gyártósemlegesség R5.3), HAR001–002 (statikus; `NOT_LOADED` a használt harnessen HIGH, máshol INFO; csak Claude Code és Codex `LOADABLE`, a többi `NOT_TESTED`).
- Új hibakódok: `SKILL_UNKNOWN_ID`, `SKILL_AMBIGUOUS_ID`, `SCANNER_MISSING` (a D3 fogja használni).

# CFA4-DEV-NVIDIA-SKILLEVALUATOR-001 – A teljes hátralévő folyamat egyetlen tervben (1.0)

**Állapot:** JÓVÁHAGYVA (István, 2026-12-11) · **Dátum:** 2026-12-11 · **Nyelv:** magyar
**Cél:** egyetlen dokumentum, amely a *teljes* hátralévő munkát lefedi D3-tól a P9-ig. **Egyetlen jóváhagyás után nincs több részterv és nincs több jóváhagyási kör**:
a munka a lenti kapuk szerint halad, és csak a „Megállási pontok” (6. pont) listán szereplő okból áll meg.
**Alap (nem új terv, ez foglalja össze):** FINAL 1.2 terv (`docs/plans/CFA4-DEV-NVIDIA-SKILLEVALUATOR-001-FINAL-1.2-terv.md`, AI_modules `main`), P réteg részterv FINAL 1.0 (projektmappa), D-Q1…D-Q7 elfogadva.

## 1. Hol tartunk (2026-12-11)

| Csomag | Állapot |
|---|---|
| D0, D1 (editor), D2 (AI_modules #101) | kész, beolvadt |
| D3.0 SkillSpector 2.13.7 | PR [#128](https://github.com/ubuntuokos/CFA4-AI_modules/pull/128) **beolvadt** (2026-12-11, gazda); a tényleges telepítés-validálás nyitva (lásd 6/2. pont) |
| D3 adapter, D4, D5, D6 | nem indult |
| P1–P9 | nem indult |

## 2. Hol van leírva a terv (egy hely)

| Mit | Hol |
|---|---|
| Teljes terv, munkacsomagok, döntések | `docs/plans/…-FINAL-1.2-terv.md` (§6, §6a, §10) |
| P réteg részletei, parancsok (§4), séma (§5), GUI (§6) | projektmappa: `…-P-reteg-reszletterv-FINAL-1.0.md` |
| A hátralévő folyamat egyben (ez) | ez a fájl; jóváhagyás után változatlanul a `docs/plans/` alá |

## 3. Az átfedés (SKILLS-PLAN-001) – eldöntve

István 2026-12-11: **J1 részleges haladás.** A registryt nem érintő részek haladnak; a registry-érintő részeket (D3 tanúsítvány-tárolás, `state.jsonl`, D5) úgy építjük,
hogy a tulajdonlásról szóló döntés (alább, 6/1. pont) ne zárjon ki semmit: a registry-réteg egy vékony `registry.py` interfész mögött van (D1-ben már így), a leképezés később cserélhető.
Javaslatom a végső tulajdonlásra: **egy** skill-registry, a SkillEvaluator D1/D5 elrendezése az alap, a SKILLS-PLAN erre épít capability-típusokkal. Ezt a gazdával kell egyeztetni (R1.4); ez az egyetlen külső függés a D5-nél.

## 4. Hátralévő munkacsomagok, sorrendben

Minden csomag: saját ág friss `main`-ből, egy PR = egy téma, Ready for review, a „Gazda: …” issue listázza; kockázatos PR-on CodeRabbit. A méret S/M/L a FINAL 1.2 szerint.

### D réteg (fejlesztői skill-QA, Python, `python/cfa4_devtools/skillqa/`)

| # | Csomag | Tartalom (rövid) | PR | Függ | Kockázatos PR? |
|---|---|---|---|---|---|
| 1 | **D3.0** | SkillSpector 2.13.7, hash-zárolt telepítés | #128 (beolvadt) | – | igen (telepítő, `.claude/`) |
| 2 | **D3a** Szkenner-adapter | `skillqa/scan.py`: alfolyamat, szűrt környezet, időkorlát, méretkorlát, JSON-séma, `--no-llm --fail-on-incomplete`; severity-normalizálás; `INCOMPLETE` → soha PASS/WARN; OSV alapból ki; hibakódok (`SCANNER_MISSING`, `SKILLQA_OUTPUT_INVALID`, `SKILLQA_TIMEOUT`) | 1 | D3.0 beolvadt | nem |
| 3 | **D4a** Policy + gate-függvény | `config/dev/skillqa-policy.toml` (`policy_version`), egyetlen kiértékelő függvény: PASS/WARN/REVIEW/BLOCK a FINAL 1.1 §7 szerint | 1 | D3a | igen (`config/dev/…` policy) |
| 4 | **D3b** Áttekintési tanúsítvány | `review` rekord (ki, mikor, verdikt, jegyzet, `input_sha256`) a registrybe; a `cfa4-skill-review` skill írja a belépőn át | 1 | D3a, **registry-döntés (6/1)** | igen (`.claude/`) |
| 5 | **D4b** Állapotgép + audit | `state.jsonl` állapotgép (`imported`…`disabled`), parancsok: `activate/deactivate/quarantine/release`, `--confirm`, felülbírálás; `cfa4_audit` adapter, fail-closed (`AUDIT_UNAVAILABLE`), DB nélkül az olvasó igék működnek | 1 | D4a, D3b | nem |
| 6 | **D5** Jelentés + fájl-registry | JSON-séma `cfa4.skillqa.report/1` a repóban; Markdown-jelentés; `reports/<id>.json` hozzáfűzéssel; újravizsgálási triggerek, `list --stale`, `validate --mode revalidate` | 1–2 | D4b, **registry-döntés (6/1)** | nem |
| 7 | **D6** Korpusz és tesztek | inert szintetikus korpusz (`python/tests/skillqa_corpus/`), unit, integrációs, offline, mutációs fuzz; CI csak címkés teljes futásra | 1 | D3a–D5 (részben előrehozható a D3a után) | igen (korpusz riaszthat) |

Elfogadás: a FINAL 1.2 „Elfogadási kritériumok” D1–D5 sorai és a 6a.6 (CI: `ruff`, `mypy` strict, `pytest`; SkillSpector-tesztek nem zöld bizonyíték, ha kihagyottak).

### P réteg (termék; a D5 után)

| # | Csomag | Tartalom | Belépés | Kockázatos PR? |
|---|---|---|---|---|
| 8 | **P1** Engine-parancsok | `skill.*` parancsok (10 db, P-Q1 szerint Rust homlokzat a Python belépő fölött), CLI/MCP, automatizálási azonosítók, `cargo xtask layers` | D5 kész | nem |
| 9 | **P4** Harness-profil | csak Claude Code és MCP tényleges útvonalak; többi `NOT_TESTED`; ThinkRail/Pi `UNSUPPORTED` | P1 | nem |
| 10 | **P2** PG-registry | `skills` séma, migráció; a fájl-registry marad az igazság, a PG index (P-Q4); DB nélküli út megmarad | PG-3 kész, **DATA-PG sématérkép módosítás: gazda** | igen (séma) |
| 11 | **P3** Qt6 felület | registry, részletek, biztonság, kompatibilitás, import/vizsgálat, review-sor, karantén; `i18n/`; kötelező védelem: PlainText, vezérlőkarakter-szűrés (P-Q5) | P1, QT6-FINISH-001 állása | nem |
| 12 | **VISION §5** szöveg | az ügynök-skillek kezelése irány (a P-terv 8. pontjának szövege) | István jóváhagyta a szöveget (2026-11-28) | igen (`VISION.md`), külön PR |
| 13 | **P5** Deduplikáció | exact + lexikális (MinHash), modell nélkül; kapcsolatok csak javaslat | P2 | nem |
| 14 | **P6** Szemantikus dedup | Media Intelligence beágyazó réteggel | PG-4 és MI-P10 döntés | nem |
| 15 | **P7** Sandbox-profil | `skill-eval-host` a `cfa4-sandbox`-ban, erőforráskorlát (H2) | SECURITY-001 B3/B7 | igen (`crates/sandbox`) |
| 16 | **P8** Tier 3 | baseline vs skill futtatás, reprodukálható konfiguráció, 3 futás/feltétel | P7, COST-GATE-001 S2, DG-06/07 | – |
| 17 | **P9** Skill Lift jelentés | összehasonlítás, regresszió, költségváltozás | P8 | – |

Ütemezés: a D-sor (1–7) egymás után, a P-sor a belépési feltételek szerint (FINAL 1.2 §10: F2–F8). A terv nem foglal le gépidőt; a P3 és a PG-függő csomagok más projektek állapotától függnek.

## 5. Egy jóváhagyás, ami mindent fed

A jóváhagyás kimondott szövege (javaslat): **„jóváhagyva: a SKILLEVALUATOR hátralévő teljes terve (HATRALEVO-TELJES-TERV 1.0)”**. Ez fedi:
1. a 4. pont minden csomagjának megkezdését a megadott sorrendben és belépési feltételekkel (R1.1);
2. a D3.0 (#128) és a későbbi PR-ok Ready for review jelölését és a „Gazda: …” issue-kat;
3. a terv végleges helyre vitelét: változatlan tartalommal `docs/plans/` (R1.14a).

A beolvasztás **nem** része (R1.7): azt a gazda végzi a te ugyanabban a gazda-hívásban adott jóváhagyásoddal.

## 6. Megállási pontok (csak ezekért állok meg, mást nem kérdezek)

1. **Registry-tulajdonlás (D3b, D5):** a gazda és a tulajdonos döntése (R1.4). Addig a D3b/D5 vár, a többi halad. *Az egyetlen D-oldali blokkoló.*
2. **D3.0 telepítés-validálás:** a munkamenetből az NVIDIA/SkillSpector tároló nem érhető el; a tényleges `install-skillspector.sh` futtatás egy hozzáféréssel rendelkező környezetben szükséges a #128 beolvasztása előtt. Ha ezt te vagy a gazda lefuttatod, a D3a indulhat; addig a D3a a SkillSpector kimenetét **fixture-rel** (a D0 mért JSON-jával) építi és tesztelheti, tehát nem blokkolt.
3. **P2:** DATA-PG sématérkép módosítás (másik projekt, gazda + tulajdonos).
4. **P3:** a Qt6-átállás állapota (QT6-FINISH-001).
5. **P7:** SECURITY-001 B3/B7 (másik projekt).
6. **P8–P9:** COST-GATE-001 S2 és DG-06/07; fizetős hívás nincs.
7. Bármilyen eltérés ettől a tervtől vagy a FINAL 1.2-től (R1.2): megállok és md-ben kérek jóváhagyást.

## 7. Nyitott kérdés (egy)

A 6/2 pont: ki és hol futtatja le a SkillSpector 2.13.7 telepítést a #128 beolvasztása előtt (te a gépeden, vagy a gazda hozzáféréssel rendelkező munkamenete)? Ha nem válaszolsz, a D3a a 6/2 szerint fixture-rel halad, a #128 pedig a validálásig a gazdánál vár.

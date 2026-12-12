# CFA4-DEV-AI-ORCHESTRATION-001 – F2 / WP0: szabályleltár (jóváhagyásra)

**Állapot:** JÓVÁHAGYOTT (István, 2026-11-25); WP0 kimenet, csak olvasás; a repóban semmi nem változott, PR nincs. **Dátum:** 2026-11-25.
**Alap:** `main` friss klónja; a [F2 tervezet](CFA4-AI-ORCHESTRATION-F2-tervezet.md) WP0 pontja.
**Cél:** a WP2 szabályjegyzék (`rules.toml`) alapja: mi kötelező, hol él, hogyan érvényesül, mi ütközik.

## 1. A négy szövegforrás és a rangsoruk

| Forrás | Szerep | Rangsor |
|---|---|---|
| `AGENTS.md` | a soha meg nem szegendő szabályok; a CFA4 szakasza elöl, felülírja az örökölt szöveget | 1. (ütközésnél ez nyer, saját szöveg szerint) |
| `CLAUDE.md` | munkautasítások és „non-negotiables”; maga is az `AGENTS.md`-re mutat | 2. |
| `docs/coordination.md` | PR-, ág-, gazda- és terv-szabályok (§2.1–2.14, §3–4) | `VISION`/`AGENTS` mellett az orchestration README szerint az 1. szint |
| `docs/agents.md` Part 2 (§4–7) | orientáció, autonóm munkahurok, döntési szabályok, Definition of Done | 3. (leíró, nem „soha” szabály) |

Rangsor az orchestration README szerint: VISION/AGENTS/coordination → FINAL 1.0–1.2 → AIQT 1.0.6.

## 2. Leltár: javasolt szabályjegyzék-tételek

Érvényesítési szint: **ci** (CI-ellenőrzés bukik), **hook** (Claude Code hook megállítja), **text** (csak szöveg).
A „meglévő mechanizmus” oszlop a repóban ténylegesen megtalált ellenőrzés.

| Javasolt ID | Szabály (rövid) | Forrás | Szint ma | Meglévő mechanizmus |
|---|---|---|---|---|
| R-001 | Soha ne omoljon össze (never crash) | AGENTS §0 | ci | clippy `-D warnings`, tesztek |
| R-002 | Csak Linux x86_64; nincs más platform-workflow | AGENTS CFA4 szakasz | text | – (a `layers`/`assets` nem fedi) |
| R-003 | A teljes CI csak workflow_dispatch / `cfa4-full-validation` címkére fut | AGENTS CFA4, CLAUDE | ci | `ci-linux.yml`, `pr-check.yml` |
| R-004 | Licenc: GPL-3.0-or-later, tiltott GPL-2.0-only/AGPL/zárt kód a saját kódban | AGENTS CFA4 | ci | `deny.toml`, `test_license_inventory.py` |
| R-005 | Upstream márkanév nem kerülhet a tárolóba | AGENTS CFA4 | ci | `python/tests/test_independence.py` |
| R-006 | Nincs Adobe-asset; minden asset licencelt és forrásmegjelölt | AGENTS §1 | ci | `cargo xtask assets` |
| R-007 | Clean-room: nem vizsgálunk alkalmazás-belsőt | AGENTS §2, agents §6 | text | – |
| R-008 | Média-backendek csak `cfa4-route`-on át; GStreamer/FFmpeg a megengedett kivétel | AGENTS CFA4 | text/ci | `cargo xtask layers` részben |
| R-009 | Rétegzés: L5 alatt nincs egui/winit/… | CLAUDE | ci | `cargo xtask layers` |
| R-010 | Pontos idő: csak `Tick`, nincs f64 másodperc | CLAUDE | text | – |
| R-011 | Naptári idő `chrono`-n át | CLAUDE | text | – |
| R-012 | Minden parancs; minden widget automation id-t kap | CLAUDE | text | részben tesztek |
| R-013 | Minőségi kapuk commit előtt (`cargo xtask ci` + tesztek) | CLAUDE, agents §7 | ci | CI |
| R-014 | Fordítások csak az `i18n/`-ban | AGENTS CFA4 | text | – |
| R-015 | GPU-gyártósemlegesség | AGENTS CFA4 | text | – |
| R-016 | Qt6 GUI az új UI helye; az egui befagyasztva | AGENTS CFA4, CLAUDE | text | – |
| R-017 | Friss `main`-ből ág; ne építs nyitott PR-ra | coord §2.1 | text | – |
| R-018 | Egy PR = egy téma | coord §2.2 | text | – |
| R-019 | Kész PR-t nem olvasztod be (csak a gazda) | coord §2.3, AGENTS elöl | text (+ jogosultság) | ruleset részben; F1: merge-jog 0 jóváhagyással |
| R-020 | Más PR-jához/ágához nem nyúlsz; egy ág, egy tulajdonos | coord §2.4 | **hook + ci** | `scripts/dev/branch_owner_guard.py` (PreToolUse hook), `cfa4-branch-ownership.yml` |
| R-021 | Közös fájlokban csak a saját sor | coord §2.5 | text | – |
| R-022 | 30-nál több nyitott PR esetén új munka csak tulajdonosi kérésre | coord §2.6 | text | – |
| R-023 | Munka végén nincs PR nélküli/ideiglenes ág | coord §2.7 | text | gazda jelent |
| R-024 | Projekthatár: másik projekt feladatát nem veszed át | coord §2.8, agents §5–6 | text | – |
| R-025 | CodeRabbit csak kockázatos PR-on, a megállapításokra válasz kötelező | coord §2.9 | ci részben | `CodeRabbit` check-run |
| R-026 | Fejlesztés csak tulajdonosi jóváhagyott terv alapján; tervmódosítás után megáll | coord §2.10, CLAUDE 3. lépés | text | – |
| R-027 | Terv hely- és formaszabálya | coord §2.11 | text | – (lásd ütközés C-2) |
| R-028 | Átadás/gazda-átvétel jelölése a PR-ban | coord §2.12–2.13 | ci részben | `cfa4-branch-ownership` |
| R-029 | Kihagyott fizikai teszt feljegyzése | coord §2.14, AGENTS | text | – |
| R-030 | PR-leírás kötelező mezők (`Munkamenet:`, feladat-ID, projekt) | coord §2.4; F0 v3 GAP-C1 | ci részben | `Munkamenet:` igen; feladat-ID/projekt nem |
| R-031 | Minden zöld lépés után commit + push (8.15a) | FINAL 1.2 | text | – (**még nincs a repóban**, GAP-C3) |
| R-032 | Egy munkamenet = egy konténer = egy ág = max. 1 PR (TC-02) | FINAL 1.2 D-C3 | text | – (a repóban sehol nincs leírva) |
| R-033 | Csak olvasó alügynökök a review/ellenőrzésre | FINAL 1.2 | hook-szerű | `.claude/agents/` (csak Bash/Read stb.) |
| R-034 | Őszinte jelentés: mért vs. becsült, részleges ≠ kész | agents §7 | text | – |

Összesen 34 tétel. **ci/hook szintű:** R-001, 003, 004, 005, 006, 009, 013, 020 (+ részben 025, 028, 030). A többi ma csak szöveg.
Ez az, amit TC-01 „végrehajtási szinten is” követelménye szerint a WP4 szűkíthet.

## 3. Ütközések és hiányok (tulajdonosi döntésre; semmit nem javítottam)

**C-1 – autonóm munkahurok ↔ előzetes jóváhagyás (D-F2-1).** A F0 v2 5.3/1 óta nagyrészt rendeződött: a `CLAUDE.md` 3. lépése
és az `agents.md` §5/1 már a saját projekthez és a jóváhagyott tervhez köt, és a `coordination.md` §2.10 mindkettő fölött áll.
**Maradék szövegi feszültség:** (a) `CLAUDE.md` 3. lépés vége: „Otherwise don't stop to ask unless it lists the decision as the user's”;
(b) `agents.md` §6: „Don't block on choices you can make yourself” – ezek önmagukban azt sugallják, hogy tervmódosítás-jellegű
döntést is magad hozol, szemben a §2.10-zel („nem dönt maga: jóváhagyást kér”). Javaslat (a D-F2-1 szerint): egymondatos
kereszthivatkozás mindkét helyre („a jóváhagyott terv keretein belül; tervmódosítás: coordination §2.10”); külön kis PR, WP2 előtt.

**C-2 – terv helye (D-F2-4).** A `coordination.md` §2.11 szerint minden terv a `docs/plans/`-ba kerül, PR-rel; a te szabályod
szerint a terv jóváhagyásra md-fájlban készül, nem PR-ban. A két szabály nem zárja ki egymást, ha a sorrend: md jóváhagyás →
a változatlan jóváhagyott terv bekerül a repóba. A §2.11 szövege ezt a sorrendet nem mondja ki; a jegyzékbe R-027 így kerülne
(„terv: előbb jóváhagyás, utána a repóba”). A §2.11 szövegét **nem módosítom** jóváhagyás nélkül (a `coordination.md` kockázatos, szabályfájl).

**C-3 – hiányzó szabályok a repóban.** R-031 (8.15a push-szabály) és R-032 (TC-02 egy konténer/ág/PR) csak a FINAL 1.2-ben vannak;
`docs/agents.md` §5 és `coordination.md` nem tartalmazza (F0 v3 GAP-C3 javaslata: `agents.md` §5 kiegészítése). WP2-ben forrásként
a FINAL 1.2 szerepelne; a repóbeli szabályfájlba emelés külön, jóváhagyott kis PR (szabályfájl → CodeRabbit kell).

**C-4 – paritásra érett, de ellenőrizetlen tételek.** R-002, R-010–R-012, R-014–R-016, R-021–R-024, R-026, R-029, R-034 ma csak
szöveg, géppel nem ellenőrizhető. A WP2 paritásteszt őket csak „létezik forrása és hivatkozása” szinten fedi, a tényleges
betartást nem. Ezt a jegyzék `text` szintként mutatja; nem állítunk többet.

**C-5 – WP4 előfeltétel:** a `.claude/settings.json` ma egyetlen hookot tartalmaz (`branch_owner_guard.py`, Bash PreToolUse) és a
`opusplan` modellt. Más tiltás (CI-kapu megkerülése, `main`-re push, upstream márkanév) hookkal még nincs védve. A WP4 ide bővítene,
a D-F2-3 szerint csak a jegyzék elfogadása után.

## 4. Javaslat a következő lépésre

1. Te jóváhagyod ezt a leltárt (vagy módosítást kérsz).
2. **Ha jó:** WP1 (AIQT-profil) és WP2 (jegyzék + paritásteszt) külön munkamenetben indulhat; a C-1 két mondatos pontosítása előbb vagy WP2-vel
   egy időben külön PR-ban; a C-3 külön döntés.
3. Az R-azonosítók a WP2-ben `CFA4-RULE-0xx` formát kapnak; a fenti sorrend és a 34 tétel a kiindulás, a WP2 PR-ja ezt hűen követi.

Nyitott kérdés neked: a C-1 és C-3 szövegmódosításait (szabályfájlok, `AGENTS.md`/`CLAUDE.md`/`agents.md`) kéred-e az F2 részeként, vagy
hagyjuk őket, és a jegyzék csak megjelöli az ütközést. Javaslat: kérd őket, két külön, kis PR-ban, a WP2 előtt.

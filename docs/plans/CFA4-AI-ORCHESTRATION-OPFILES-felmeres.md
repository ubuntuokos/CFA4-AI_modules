# OPFiles.ai felmérés a CFA4 AI-ORCHESTRATION F2 szemszögéből (jóváhagyásra)

**Állapot:** TERVEZET, tulajdonosi döntésre vár. Csak olvasás: a CFA4 repóban semmi nem változott, PR nincs, beolvasztás nincs.
**Dátum:** 2026-11-25. **Kérte:** István. **Típus:** felmérés és javaslat, nem terv és nem engedély.
**Összevetett anyagok:** [F2 tervezet](CFA4-AI-ORCHESTRATION-F2-001.md) (jóváhagyott), [WP0 leltár](CFA4-AI-ORCHESTRATION-F2-WP0-leltar.md) (jóváhagyott),
[CFA4-AIQT-PROFILE-001](../development/ai-orchestration/CFA4-AIQT-PROFILE-001.md) (tervezet, #1852), `docs/coordination.md`, `AGENTS.md`/`CLAUDE.md` a friss `main`-en.

## 1. Rövid válasz

**Az OPFiles gondolatait érdemes átvenni, az eszközét és a tárolóját most nem.** Három kis tervelvet (generált nézet + CI-eltérésőr, törölhetetlen azonosítók,
„nem tudom értékelni = bukik”) pontosan illik az F2 WP2/WP3 csomagjaiba, és semmi új függőséget nem hoz. A teljes OPFiles-tároló (`.working/`, `opf` CLI)
viszont ma három okból nem illik: a szabvány vázlat és a referencia-CLI egy olyan tárolóformátumot ír, amelyet maga a szabvány nem definiál és nem frissíthető;
a `.working/` tároló közös, git-ben követett fájljai ütköznek a CFA4 párhuzamos, sok-PR-os működésével; és az OPFiles **nem tartalmaz szabály- vagy követelménytípust**,
vagyis a WP2 `rules.toml` és a WP3 követelménygráf feladatát nem oldja meg.

Az ajánlás (A változat) az F2 tervének kis módosítása, ezért `coordination.md` §2.10 szerint **új tulajdonosi jóváhagyás kell**; amíg nincs, a munka a jóváhagyott F2 szerint megy.

## 2. Mit olvastam, és mit nem

- **Olvastam:** opfiles.ai főoldala; a `jposluns/guardrails` tároló `opf/` mappája: `README.md`, `spec/OPF-SPEC.md` (a fejezetek: 1, 3, 4.2, 8.1, 10, 11, 16, 16.1),
  `spec/OPF-QUICKSTART.md`, `opf/enforcement/` (Claude hook, CI-recept, platformlista), `opf/tools/opf.py` fejléce és Python-verzióellenőrzése; a gyökér `ENFORCEMENT.md`, `CHANGELOG.md`, `VERSION`, `LICENSE`.
  A kiindulás a tároló 2026-11-25-i `main` állása (1.1.1-dev), sekély klónnal.
- **Nem olvastam végig:** a 195 KB-os specifikáció többi fejezetét (rekordműveletek, adoptálás, rotáció, szivárgási nyilatkozatok), a 255 KB-os `OPF-IMPLEMENTATION-PROMPT.md`-t, a `_vendor` mappa harmadik féltől származó anyagait és licencét.
- **Nem futtattam:** az `opf` CLI-t. Python 3.14+ kell hozzá (a futó környezetben 3.13 van), és a futtatás nélkül a CLI viselkedéséről csak a saját állapotleírásából tudok, nem megfigyelésből (AIQT-C07).
- **Nem néztem:** a tároló történetét és a karbantartói aktivitást (sekély klón), az önálló `jposluns/opfiles` tárolót (a honlap erre mutat; a kért tároló a `guardrails`, amelyben az `opf/` mappa van).
- A koordinátori összefoglaló állításait az eredetivel egyeztettem: egyeznek (TOML-rekordok, generált Markdown, drift gate, a CLI-igék állapota szó szerint ugyanaz a README-ben és a honlapon).

## 3. Mi az OPFiles valójában

- **Cél:** projekt-műveleti rekordok (backlog, befejezési elismervény, worklog, megállapítás, döntések, blokkok, átadás, hivatkozások, társprojekt-munka) gépi TOML-forrásban,
  belőlük generált Markdown-nézetek, és egy ellenőrzés, amely újragenerálja a nézeteket és bájtra összeveti őket (`opf render --check`, `opf doctor`; kilépés 0/1/2).
- **Elvek (spec §3):** records first; egy forrás egy tényhez; a nézetet nem szerkesztik; **fail closed** (ami nem értékelhető, az nem „tiszta”); a rekord azonosítója nem használható újra és rekord nem törölhető (archiválás = áthelyezés).
- **Tárolás:** `.working/toml/` (manifest, `counters.toml`, `version.toml`, `worklog.toml`, típusonkénti indexfájlok) a git-tárolóban követve, alapértelmezésben a termék tárolójában; áthelyezhető külön git-tárolóba.
  12 alaptípus (BI, DN, WL, FN, PD, AD, BL, HO, RF, CN, MD, PP), 4 alapból kikapcsolt modul, 13 generált nézet, külön `CHANGELOG.md`/`VERSION` kimenet.
- **Kikényszerítés:** Claude Code `PreToolUse` tiltó hook (a `.working/` közvetlen szerkesztését, a generált nézetek és az átvétel-archívum írását tiltja; ismeretlen vagy olvashatatlan bemenetre kilépés 2, tehát fail-closed),
  CI-recept (`opf doctor --require-store` + `opf render --check`), pre-commit, Codex/Gemini/Cursor utasításfájlok.
- **Licenc:** Apache-2.0, a mellékelt harmadik fél anyagai kivételével.
- **Szerzőség:** egyetlen vezető karbantartó (a specifikáció szerint), a védjegy (AIQT) bejegyzése folyamatban.

## 4. Állapot és kockázat (megfigyelt tények)

| # | Tény (forrás) | Miért számít a CFA4-nek |
|---|---|---|
| K-1 | A specifikáció **vázlat** (spec fejléc), kelte 2026-10-24. | A formátum változhat; a jóváhagyott CFA4-tervek nem építhetnek vázlatra. |
| K-2 | A szabvány egyetlen definiált alapverziója a 2.0.0 (`homes = 2`), **a referencia-eszköz ezt még nem valósítja meg**: 1.2.0 formátumot ír, „amelyet ez a specifikáció nem definiál”, és konformanciát nem állít (spec §16.1). | Ma létrehozott tároló olyan formátumú lenne, amely a szabvány szerint sem létezik. |
| K-3 | `opf upgrade` minden hívásra 2-es kilépéssel elutasít; „nincs tárolófrissítés definiálva” (spec §16.1, README). | Nincs migrációs út a jelenlegi tárolóformátumtól a szabványosig: zsákutca-kockázat. |
| K-4 | A meglévő projektbe adoptálás nem működik: `adopt apply` és `complete` kilép 2-vel; `import`: a szokásos módok visszavonva; `migrate`, `sync`: 2-es kilépés. Csak `init` (új tároló), `render`, `doctor`, `absorb` kész; `record` részleges. | A CFA4 meglévő jegyzeteit (ROADMAP, gaps, tervek, döntések) nem lehet eszközzel átvinni. |
| K-5 | Az `opf.py` Python **3.14+**-t követel, és régebbin elutasít (`opf.py` 97. sor környéke). A CFA4 `requires-python >=3.12`, a CI és a felhős munkamenet 3.13. | Külön Python-futtatókörnyezet kellene a CI-be és a munkamenetekbe. |
| K-6 | Méret: az `opf.py` kb. 26 100 sor, a specifikáció 195 KB, a szolgáltató prompt 255 KB; a tároló nem pip-függő, de a `_vendor` harmadik féltől származó anyagot tartalmaz. | Karbantartási és licenc-leltár teher (`test_license_inventory.py`); a vendorolt anyagot nem vizsgáltam. |
| K-7 | Verzióeltérés a tárolón belül: `opf/VERSION` 1.0.5, a tároló `VERSION` 1.1.1-dev, a hook fejléce „spec 1.3.0 (draft)”-et idéz, a deklarációs fájl `spec_version = "1.2.0"`. | Az érettség jele, nem hiba; a kiadásnál kérdés, melyik állapotra hivatkoznánk. |
| K-8 | A platformlista maga írja: a Codex/Gemini utasításfájlok (`AGENTS.md`, `GEMINI.md`) és az AIQT-csomag által teljesen újragenerált fájlok **nem élhetnek együtt** (feloldatlan adoptálási előfeltétel, `platforms.toml`). | A CFA4 `AGENTS.md`-je kézzel írt, legfelső rangú szabályfájl; semmilyen generátor nem írhatja felül. |

## 5. Mi fedi egymást

| OPFiles | CFA4 (jóváhagyott F2 / meglévő) | Illeszkedés |
|---|---|---|
| Generált nézet + bájtra egyező eltérésőr a CI-ben (spec §10) | WP3: `requirements.toml` + olvasható `SPEC.md` nézet + paritásteszt | **Erős.** Ugyanaz a minta; az OPFiles szigorúbban írja le (fejléc: generált, források, forrás-hash, újragenerálási parancs, időbélyeg nélkül; LF, stabil sorrend, nincs hálózat és modell). |
| Fail closed; kilépés 0/1/2 (tiszta / lelet / nem értékelhető) | AIQT-S12, P-3 (a `branch_owner_guard.py` hibánál átenged), AC-06 (SKIPPED/BLOCKED/NOT_RUN nem siker) | **Erős.** A paritásteszt és a hook ugyanezt a szabályt kaphatja. |
| Azonosító nem használható újra, rekord nem törölhető | `CFA4-RULE-…`, `CFA4-REQ-…` azonosítók (WP2, WP3) | **Jó**, a tervben még nem kimondott követelmény. |
| Hook: a generált nézet és a nyilvántartás közvetlen szerkesztése tilos, a döntés megnevezi a szabályos utat | WP4 (tiltások hookkal), AIQT-R1 (kimondani, mi blokkolt) | **Jó** tervminta; a WP4 D-F2-3 szerint külön jóváhagyás. |
| Elismervény nélkül nincs „kész” (`done` rekord) | WP5 VERIFIED/PENDING/BLOCKED tábla, AIQT-P1/C04 | **Közepes**: a WP5 táblába elég „bizonyíték-hivatkozás kötelező”. |
| Nincs feltétlen „OPFiles konformáns” állítás; önállítás jelölése (spec §16) | AC-14 NOT_RUN, a profil „nem állítjuk, hogy AIQT-megfelelő” | **Erős**, azonos szemlélet. |
| Típusok: döntés (PD/AD/MD), megállapítás, blokk, átadás, társprojekt-munka | WP0 C-1…C-5, D-F2-1…4, „owner decision” sorok, `coordination.md` §2.8 átfedés-jelentés, „Gazda:” issue | **Fogalmi** átfedés: ma ezek szövegben és GitHub-issue-kban élnek. |
| Egyedüli író (lease) | TC-02: egy munkamenet = egy konténer = egy ág = legfeljebb egy PR | Hasonló cél, más szint: a lease egy tárolóra szól, a TC-02 a munkamenetek szétválasztására. |

## 6. Mi ütközik

1. **Nincs szabály- és követelménytípus.** A WP2 `rules.toml` (szabály-hivatkozásjegyzék, szöveg nélkül) és a WP3 követelménygráf (REQ → modul → terv → issue) feladatához az OPFiles nem ad típust.
   A legközelebbi, `preference_pattern` („állandó tulajdonosi preferencia”) és a `reference` más szemantikájú; a többi bővítés `x-<vendor>` kiterjesztés. A WP2/WP3 tehát eszköz nélkül, az OPFiles elveivel épül.
2. **Szövegforrás-modell.** Az OPFiles-ban a TOML a forrás és a Markdown generált. A D-F2-2 döntés (A) szerint nálunk az `AGENTS.md` kézzel írt szöveg marad az egyetlen szövegforrás; a „Markdown generálása TOML-ból” a mi elvetett B változatunk
   (CLAUDE.md generálása). Az OPFiles elve a **rekordokra** (követelménynézet, döntés- és megállapításnapló) használható, a szabályszövegre nem.
3. **Közös, git-ben követett állapot és a párhuzamos munka.** A `counters.toml`, `version.toml`, `worklog.toml` és az indexfájlok minden rekordváltozásnál módosulnak; a CFA4 sok párhuzamos munkamenete, ága és PR-ja
   ugyanezeket a fájlokat érintené. Ez ütközik a `coordination.md` §2.5-tel („közös fájlban csak a saját sor”, WP0 R-021), és a monoton azonosítószámlálók miatt összeolvasztási konfliktusokat várok. **Ez következtetés a specifikáció szerkezetéből, nem kipróbált megfigyelés.**
   A szabvány megoldása a külön tárolóba helyezés, de a felhős munkamenet GitHub-hatóköre és hálózata szándékosan szűk (F1, D-F1-2), ezért egy második tároló bevezetése külön biztonsági döntés lenne.
4. **Második igazságforrás a backlognak.** A CFA4 ma GitHub-issue-kban és PR-okban, a `ROADMAP.md`/`docs/gaps.md`-ben és a maintainer-helyi `plan/`-ben követi a munkát. Az OPFiles `sync` igéje (külső rendszerrel szinkron) még nem kész (kilép 2-vel),
   így két párhuzamos backlog keletkezne, ami éppen az „egy forrás egy tényhez” elvet sértené.
5. **A nyilvánosság alapértelmezése.** Az OPFiles `.working/` alapból a termék tárolójában, nyilvánosan él; a CFA4 a terveket és az állapotot szándékosan kézen belül tartja (`plan/` gitignore), a tervek jóváhagyása pedig István szabálya szerint md-fájlban,
   nem PR-ban történik. Az OPFiles rekordváltozásai commitok lennének, vagyis PR-ba kerülnének.
6. **AIQT-profil és a már meghozott döntés.** A profil az AIQT-X2 pontot („fejlesztési idejű védelmek: ág, review, merge, commit-attribúció, repó-módosítás”) **KIHAGYVA**-ként rögzíti; ezekre a CFA4 saját szabálya a `coordination.md`.
   Az OPFiles ebbe a körbe tartozik (az AIQT Guardrails fejlesztői csomag része, és a „records first” szabály a Guardrails `ENFORCEMENT.md`-jében van; a CFA4 AIQT 1.0.6 fájljában ilyen szabályt nem találtam). A teljes átvétel tehát megnyitná az X2 döntést, ami tervmódosítás.
7. **Nyelv és utasításterhelés.** A CLAUDE.md minden munkamenet elején betöltődik; az OPFiles munkafolyamata (`opf record`, adoptálási utasítások) ezt növelné, miközben a projekt költségkerete (#367, `opusplan`) pont ennek korlátozására szól.
   Az OPFiles-pack maga is tartalmaz utasításköltség-kaput (`INSTRUCTION-BUDGET.md`), ami jelzi, hogy a probléma valós.

## 7. Mit érdemes átvenni, és mit nem

### Átvenni (az F2-be, kis módosítással; a CFA4-szövegek nem módosulnak)

| # | Elv | Hova | Mit jelent konkrétan |
|---|---|---|---|
| T-1 | Generált nézet + eltérésőr | WP3 (és ahol WP2 nézetet generál) | A `SPEC.md` determinisztikus generátorból készül (`requirements.toml` → `SPEC.md`), fejléce: „generált, ne szerkeszd”, források, forrás-hash, újragenerálási parancs, időbélyeg nélkül; LF, stabil sorrend. A pytest újragenerálja és bájtra összeveti. A transzformációk zárt halmazból (szűrés, rendezés, csoportosítás, oszlopválasztás) jönnek. |
| T-2 | Fail closed | WP2, WP3, WP4 | Hiányzó, olvashatatlan vagy értelmezhetetlen bemenet (pl. `rules.toml`) **bukik, nem hagyja ki**. A WP4 hookoknál: a döntés megnevezi a szabályos utat és az okot; olvashatatlan bemenetre blokkol. (A meglévő `branch_owner_guard.py` átengedő viselkedése külön ügy, P-3.) |
| T-3 | Azonosító nem használható újra, nem törölhető | WP2, WP3 | `CFA4-RULE-…`/`CFA4-REQ-…` kiosztás után örök; megszüntetés = `status = "retired"` (+ ok). Külön számlálófájl nélkül: a teszt a `main`-hez képest ellenőrzi, hogy egyetlen azonosító sem tűnt el (így nem lesz ütközésforró fájl, lásd 6/3). |
| T-4 | „Kész” bizonyíték nélkül nem az | WP5 | A VERIFIED sor kötelezően CI-futásra vagy parancs-kimenetre hivatkozik; hivatkozás nélkül PENDING. |
| T-5 | Konformanciaállítás körének felsorolása | WP5 | Már az AC-14 szerint; elég átvenni a megfogalmazást („mit értékeltünk, mit nem”). |

### Nem átvenni (most)

- Az `opf` CLI mint függőség, a `.working/` tároló, a 13 nézet, a számlálók/lease/journal, az `opf adopt` folyamat: K-2…K-6 és a 6/3–6/5 pont miatt.
- Az `opf/enforcement/` csomag beültetése (Claude hook, CI-recept): ismeri a `.working/` tárolót, nélküle használhatatlan; a tervmintát vesszük át (T-2), a kódot nem.
- AGENTS.md / CLAUDE.md generálása vagy utasításfájl-beültetés: ütközik a D-F2-2 (A) döntéssel és a K-8 pontban rögzített együttélési problémával.
- `CHANGELOG.md`/`VERSION` kiadási lánc, `opf absorb`: a CFA4-nek nincs `CHANGELOG.md`-je, és a kiadás nem az F2 tárgya.
- Döntés-/megállapításnapló mint rekordtípus (PD/AD/MD/FN): hasznos lehetne az „owner decision” sorok és a D-F2 döntések rendezésére, de ez külön terv, saját jóváhagyással (lásd D-OPF-3), és nem az F2 hatóköre.

## 8. Javasolt F2-módosítás (csak ha az A változatot jóváhagyod)

Mindegyik kicsi, a hatókör nem nő, és nincs új függőség. A módosítás `coordination.md` §2.10 szerint újabb jóváhagyáshoz kötött, addig a munka az eredeti F2 szerint megy.

- **WP1:** a profilba egy mondat az AIQT-X2-nél: „az OPFiles felmérve (OPFILES-felmérés), nem átvett”.
- **WP2:** T-2 (hiány = bukás) és T-3 (azonosító nem tűnhet el a `main`-hez képest) a paritásteszt követelményei közé.
- **WP3:** T-1 a `SPEC.md` generálására és a bájt-összevetésre; T-3 a `CFA4-REQ-…` azonosítókra.
- **WP4:** T-2 a hookok kialakítási szabályába (ha D-F2-3 jóváhagyott).
- **WP5:** T-4 és T-5 a jelentés szabályaiba.

## 9. Újraértékelési feltételek (ha később a teljes átvétel is szóba jön)

Csak akkor érdemes újra felmérni, ha mind teljesül: (1) a specifikáció kilép a vázlatból; (2) a referencia-eszköz a 2.0.0 alapformátumot írja és konformanciát állít; (3) létezik definiált tárolófrissítés (`opf upgrade`), és az `adopt apply` meglévő projektre működik;
(4) a párhuzamos-ágak kérdése (6/3) kipróbálva, megoldott (külön tároló vagy sorbarendezés nélküli azonosítók); (5) a Python-követelmény illeszthető a CFA4 CI-hez; (6) a vendorolt anyagok licence átvizsgálva.

## 10. Döntések, amik a tieid

- **D-OPF-1 – irány.** (A) elveket átvesszük, eszközt nem (**javaslat**); (B) csak megfigyelés: a 9. pont feltételeit figyeljük, az F2 változatlan; (C) teljes átvétel most (nem javaslom: K-2…K-5, 6/3).
  Indoklás az A mellett: a három elv (T-1…T-3) már a következő két csomagban hasznot hoz és semmibe nem kerül; a tároló átvétele ma zsákutca-kockázatot és párhuzamosságból eredő ütközést hozna.
- **D-OPF-2 – ha A:** jóváhagyod-e a 8. pont szerinti kis F2-módosítást (új jóváhagyás kell, §2.10)? A jóváhagyásig WP0-nak megfelelően semmi nem indul el ezen a címen.
- **D-OPF-3 – döntésnapló rekordtípusokkal (külön, később).** Kérsz-e külön tervet az „owner decision” sorok és a D-… döntések gépi nyilvántartására (nem OPFiles-eszközzel, csak az azonosító- és eltérésőr-elvekkel)? Javaslat: most nem, az F2 záró jelentése (WP5) után újra felvetem.
- **D-OPF-4 – próbafuttatás (nem kötelező).** Kérsz-e egy eldobható, a CFA4 repón kívüli kipróbálást (`opf init` + `render --check` + `doctor` üres tárolón, Python 3.14-gyel, ha a környezet telepíteni engedi), hogy a K-4, K-5 és 6/3 pont megfigyelésen álljon, ne csak olvasáson? Javaslat: csak ha az A-tól eltérnél; az A nem igényli.

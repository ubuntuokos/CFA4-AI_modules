# CFA4-DEV-NVIDIA-SKILLEVALUATOR-001 – AI Skill Quality & Security: teljes terv (FINAL 1.2)

**Állapot:** **VÉGLEGES, JÓVÁHAGYVA (István, 2026-11-29).** Egyetlen, teljes terv (1.2). Az 1.1 (jóváhagyva 2026-11-28) szövege teljes egészében
benne van; ehhez kerültek: az adatvédelem (5. pont 10.), a Tier 3 statisztikai szabály (5. pont 11.), a roadmap-viszony (10. pont)
és a D2–D5 kidolgozása a D-Q1…D-Q7 döntésekkel (6a. pont). A jóváhagyás **nem** jelent merge- vagy release-engedélyt
(`docs/coordination.md` §2.10); a beolvasztás a gazda dolga. A terv minden további módosítása újabb jóváhagyást kér.
Kész: D0 (PR #1980, beolvasztva), D1 (leírás: `docs/plans/…-D1-skill-intake.md`, kód: PR #2061).
**Tulajdonosi döntés (István, 2026-11-28):** a 3. pont (Döntési kapuk) javaslatai **elfogadva**: DG-00 = D réteg most,
P feltételesen; DG-01…DG-09 a javaslat szerint. A DG-10 (megkezdés) továbbra is külön engedélyt kér.
**A 12. pont javaslatai is elfogadva (István, 2026-11-28):** csak D réteg most; H2 erőforráskorlát D0-ban mérés után;
SkillSpector termékként csak P3 után; felhős szolgáltató marad „nem”; skill-formátum első körben csak Claude/`.agents`;
SkillEvaluator: nincs kódátvétel, csak funkcionális minta; a jóváhagyott terv a `coordination.md` §2.11 szerint a repóba
kerül (`docs/plans/`), a te jóváhagyásod után, és te hívod a gazdát.
**Módosító döntés (István, 2026-11-28, E2):** az alkalmazás (a skill-QA, benne a SkillSpector-alapú vizsgálat) **a CFA4
termék része lesz**. Ez felülírja az „első körben csak D, P feltételes” javaslatot: a P réteg **vállalt cél**, nem
opcionális; a D réteg marad az első szállítási lépés, mert a P erre épül. DG-00 = „D + P”, DG-02 = „termékrész”.
A hozzá kapcsolódó előfeltételek (hash-zárolt függőségek, külön felügyelt folyamat, csomagolási és licenc-szabályok) nem
oldódnak fel, lásd 3. pont és 9. pont. Tervmódosítás: jóváhagyásig a munka áll (§2.10).
**Módosító döntés (István, 2026-11-28, E4):** a skill-kezelés **termékfunkció** a CFA4-ben. Következmények: (1) a „skill”
fogalma a termékben új, definiálása a D0 feladata (a 2.1 pont szerinti kör); (2) a `VISION.md` új területtel bővül
(a §5 MI-funkciók közé, külön PR, tulajdonosi jóváhagyással, mert a `VISION.md` a legfelső szintű cél); (3) a skill-kezelés
a parancsregiszteren, az MCP-n és a Qt6-on át elérhető, mint minden termékfunkció; (4) nem keveredik az MI-worker
manifesttel és a `cfa4-ai-registry`-vel (Á4).
**Az összevetés összes ellentmondása (E1–E16) lezárva (István, 2026-11-28):** E2 és E4 a fenti módosítással, a többi
(E1, E3, E5–E16) a javaslat szerint, tehát: a terv a meglévő SkillSpector-eszközre épül; a „AI Orchestration” helyett a
létező komponensek; sandbox = `cfa4-sandbox`; DB nélküli út és DATA-PG-fázisok; Media Intelligence beágyazás; PASS/WARN/
REVIEW/BLOCK megfeleltetés; `cfa4_audit`; Tier 3 a COST-GATE-001 mögött, felhős szolgáltató felfüggesztve; parancsok és
`i18n`; licenc-regiszter; terv a §2.11 szerint a repóba, jóváhagyás után. Nyitva csak a DG-10 (megkezdés engedélye).
**Dátum:** 2026-11-28 · **Alap:** az 1.0 FINAL (projektmappa `uploads/`), összevetve a CFA4 repók tervével
**Összevetés (indoklás, forrásmegjelölés):** [`…-osszevetes.md`](CFA4-DEV-NVIDIA-SKILLEVALUATOR-001-osszevetes.md);
az „E/H/B/Á” jelölések ott vannak kifejtve.
**Donorok:** NVIDIA SkillEvaluator (nem vizsgált, licenc **nem igazolt**), NVIDIA SkillSpector v2.13.2 (Apache-2.0, a
CFA4 repóban már rögzítve). **Platform:** Ubuntu 26.04 amd64. **Működés:** helyi.

---

## 1. Mi változik az 1.0-hoz képest (összefoglaló)

1. **Két rétegre bontva:** **D réteg** (fejlesztői skill-QA, a meglévő SkillSpector-eszközre építve, Qt nélkül) és
   **P réteg** (termékintegráció: registry, Qt6 GUI, Tier 2/3). A P réteg csak a DG-00 tulajdonosi döntés után indulhat.
2. **A már megvalósított rész nem újra tervezett:** a SkillSpector wrapper, a `/cfa4-skill-review` skill, a verdict-szabályok
   és a licenc-nyilvántartás a Tier 1 biztonsági alapja (E1).
3. **Sandbox:** Landlock + seccomp (`cfa4-sandbox`), nem Docker/Podman (E5, SECURITY-001 D3).
4. **Audit:** a közös `cfa4_audit`, nem saját napló (E11). **Adat:** DATA-PG-001 szerint, DB nélküli úttal (E6).
5. **Embedding:** a Media Intelligence beágyazó rétege, PG-4 után; addig exact + lexikális deduplikáció (E7).
6. **Tier 3 fizetős modellhívás tiltott** a COST-GATE-001 S2 teljesüléséig; felhős szolgáltató felfüggesztve (E9, E12).
7. **„CFA4 AI Orchestration”** helyett a ténylegesen létező komponensek: Claude Code, a repó skillei, MCP (E3).
8. **Egységesítve:** a gate-szabályok (7. pont), a prioritások sorrendje, az elfogadási kritériumok, az állapotgép, a kötelező
   szabályok (5. pont: never crash, parancsok, i18n, CI, referenciagép, adatvédelem, Tier 3 statisztika).

---

## 2. Hatókör és rétegek

### 2.1 Mi számít „skillnek”
A **skill** itt: ügynöknek szánt, utasításokat (és opcionálisan szkripteket, eszköz- és MCP-deklarációt) tartalmazó,
könyvtárként szállított csomag (Claude `SKILL.md`-alapú, `.agents/skills` formátum). Első körben csak ezek.
**Nem skill, nem tárgya ennek a tervnek:** az MI-worker (manifest + protokoll, SDK, AI ADR 0008: ennek saját licenc-,
modell- és hardverellenőrzése van), a natív bővítmények (SECURITY-001 D7), a modellfájlok. Más formátum (Codex, Copilot CLI,
MCP-szerverleíró) csak külön, jóváhagyott bővítésként (H1).

### 2.2 Rétegek

| Réteg | Mi | Hol él | Feltétel |
|---|---|---|---|
| **D – fejlesztői QA** | Skill-intake, statikus validáció, SkillSpector-vizsgálat, gate, jelentés, fájlalapú registry. Parancssor és Claude Code skill; nincs GUI, nincs PostgreSQL, nincs MI. | `python/cfa4_devtools/`, `scripts/dev/`, `.claude/skills/`, `docs/development/` | Jóváhagyott terv (DG-10) |
| **P – termék** | Skill-registry a Qt6 GUI-ban, `skills` PG-séma, deduplikáció, harness-profil, Tier 3. **Vállalt cél** (DG-00 = D + P). | engine-parancsok + Qt6 + `cfa4-store` | a 10. pont belépési feltételei |

Indoklás: a terv azonosítója `CFA4-DEV-…` (mint a többi fejlesztőeszköz-terv), a termék `VISION.md`-je nem tartalmaz
skill-kezelő területet, ezért P csak tulajdonosi hatókör-döntéssel vehető fel (E4).

---

## 3. Döntési kapuk

Javaslat = amit a tulajdonosnak ajánlok. **Eldöntve** = a repó már rögzítette; újranyitni tervmódosítás.

| Kapu | Kérdés | Javaslat / állapot |
|---|---|---|
| **DG-00 (új)** | D réteg, vagy D + P? | **Eldöntve (2026-11-28): D + P.** A termék része; sorrend: D, majd P. |
| DG-01 | Donor kódátvétel | A SkillSpector skill-adaptációja átvéve. Új kód csak fájlonként: fejléc megtartva, `licensing.md` §5 sor ugyanabban a commitban. **Alapértelmezés: nincs kódátvétel, csak minta**; a SkillEvaluator vizsgálata (licenc, commit) a WP-D0 feladata. |
| DG-02 | SkillSpector runtime | D rétegben **eldöntve:** elkülönített venv, rögzített commit, Python 3.12–3.14 megengedett, 3.13 validálva, 3.14 külön ellenőrizendő (WP-D0). **Termékrész (2026-11-28):** a termékbe kerüléshez kötelező: hash-zárolt függőségek (`--require-hashes`), külön felügyelt folyamat (nem a motorban, ADR 0006 worker-minta), a csomagokban (`.deb`, AppImage, Flatpak, tar) a Python-futtatókörnyezet és a függőségek eredete és licence rögzítve (`licensing.md` §5), mérés a referenciagépen, hogy a lejátszás/render nem lassul. Ezek hiányában a P3 nem zárható le. |
| DG-03 | Scanner-lista | D réteg: SkillSpector (kötelező), kézi forrásáttekintés (kötelező, a meglévő skill szerint). Opcionálisan: Semgrep-szabályok. Bővítés külön döntés. |
| DG-04 | Sandbox | **Eldöntve:** `cfa4-sandbox` (Landlock + seccomp), új profil: `skill-eval-host` (hálózat nélkül). Docker/Podman kikerül. **Nyitott (H2):** CPU/memória/idő limit mechanizmusa. |
| DG-05 | Embedding modell | A Media Intelligence P10-es döntésével közös; önálló modell nem lesz. |
| DG-06 | Tier 3 provider | **Felfüggesztve**: COST-GATE-001 S2 és a VISION §8 felhős döntés előtt nincs. Csak helyi modell jöhet szóba, és az MI alsó határa (VISION §5) érvényes. |
| DG-07 | Evaluation dataset | Tier 3 előtt, a tulajdonos jóváhagyásával; a korpusz inert és szintetikus. |
| DG-08 | Gate policy | A 7. pont szerinti állapotok és megfeleltetés jóváhagyása. |
| DG-09 | Qt6 hely | A P rétegben: menüút a `skill.*` parancsok adata; nincs rögzített „AI Tools” menü. |
| DG-10 | Megkezdés | Tulajdonosi jóváhagyás, kapunként. |

---

## 4. Célarchitektúra (illesztve)

```
Skill forrás ─► Intake (hash, eredet, licenc; végrehajtás nélkül)
              ─► Parser (ellenséges bemenet: korlátok, link- és útvonalvédelem)
              ─► Validáció (struktúra, metaadat, technikai minőség)      [Tier 1, D]
              ─► Biztonság (SkillSpector + kézi forrásáttekintés)        [Tier 1, D]
              ─► Kompatibilitás (CFA4-szabályok; deklarált harness)      [Tier 1, D]
              ─► Quality Gate (PASS / WARN / REVIEW / BLOCK)             [D]
              ─► Registry (importált → érvényesített → aktivált)         [D fájl; P PG]
              ─► Audit (cfa4_audit)                                      [D, P]
              ─► Dedup (exact, lexikális, majd szemantikus)              [Tier 2, P]
              ─► Futtatásos értékelés (sandbox, baseline vs skill)       [Tier 3, P]
```

| Elem | Megoldás | Megjegyzés |
|---|---|---|
| Nyelv | D: Python (fejlesztői eszköz, `cfa4_devtools`); P: engine-parancsok Rust oldalon, a Python-scanner külön folyamatban | AGENTS: „port or keep the original language”: a scanner külön folyamatban fut, nem lassít; az indoklást a WP-D0 rögzíti |
| Scanner | SkillSpector v2.13.2, `scripts/dev/skillspector.sh`, `--no-llm --fail-on-incomplete` | online OSV.dev-ellenőrzés függőségneveket küldhet; offline: `INCOMPLETE` |
| Registry D | JSON-fájlok verziózott könyvtárban (hash-címzett), az `.fcproj` szemléletében | DB nélküli út kötelező (DATA-PG P15) |
| Registry P | PG-séma `skills` (új sor a DATA-PG sématérképben), `cfa4-store` migrációval | PG-3 után; nem keverendő a `cfa4-ai-registry`-vel |
| Audit | `cfa4_audit` adapter: import, vizsgálat, gate, aktiválás, felülbírálás, karantén | `actor_kind`: os_user / agent / system |
| Sandbox | `cfa4-sandbox` profil `skill-eval-host`; fail-closed (SECURITY-001 D4) | a skill kódját D rétegben soha nem futtatjuk |
| Jelentés | JSON + Markdown; a SkillSpector JSON-jára épülő közös séma | a GUI-nézet a P réteg |
| Embedding | Media Intelligence beágyazó réteg; `mi.embedding_model` | PG-4 után |

---

## 5. Kötelező szabályok (a CFA4-ből)

1. **Never crash** (`AGENTS.md` §0): a parser minden bemenete ellenséges; méret-, fájlszám-, mélység-, útvonal-korlát;
   szimbolikus link és `..` kilépés tiltva; tömörített bomba ellen korlát; nem UTF-8 kezelve; hibakódok angolul;
   regressziós teszt minden hibajavításhoz; mutációs fuzz a parserre.
2. **Minden egy parancs, minden ügynök-vezérelhető:** `skill.import`, `skill.validate`, `skill.scan`, `skill.gate`,
   `skill.activate`, `skill.quarantine`, `skill.report`, `skill.list`. Id, címke, menüút, paraméter, `enabled()`, `run()`.
   CLI és MCP is ezeken át. (A D réteg alatt a `cfa4_devtools` parancssor; a P rétegben engine-parancsok.)
3. **Fordítás** csak `i18n/*.tsv`-ben; a belső hibakód angol.
4. **Licenc:** GPL-3.0-or-later a CFA4 kódra; Apache-2.0 donor-anyag fejléccel és regiszter-sorral; az SDK repóba (MIT OR
   Apache-2.0) CFA4-GPL kód nem kerül. Nincs fizetős rész.
5. **Helyi működés:** nincs automatikus feltöltés (skilltartalom, belső utasítás, privát repó, jelszó, napló). Külső
   szolgáltatás **tiltott**, amíg a VISION §8 nyitott döntése nem dől el.
6. **Nincs automatikus modell-/csomagletöltés;** a felhasználó kért letöltése a `cfa4-fetch` útján, látható forrással.
7. **Import ≠ aktiválás**, két külön művelet; aktiválás csak PASS/WARN gate mellett, vagy dokumentált felülbírálással.
8. **Az értékelő védelme:** a vizsgált skill tartalma adat, nem utasítás (a `cfa4-skill-review` szabálya); a skill szkriptjét
   nem futtatjuk, nem telepítjük, nem módosítjuk; baseline-kivétel nem készül automatikusan.
9. **Mérés a referenciagépen** (`reference-machine.md`): teljesítményteszt korlátozott futással (cgroup, kijelölt magok);
   kihagyott fizikai teszt a `deferred-physical-tests.md`-be.

10. **Adatvédelem a tárolásnál:** a registry csak a tulajdonosé (0600/0700); a skilltartalom és a jelentés megőrzése
    a felhasználó döntése; törléskor a tartalom és a jelentés törlődik, az audit-naplóban csak a hash és az esemény marad
    (GDPR-tombstone, `ADR 0008 (audit)` 6. pont); skillben talált titkos adat nem kerül a jelentés szövegébe, csak hely és típus.
11. **Tier 3 statisztikai szabály:** egyetlen futásból nem állítunk megtakarítást; minimális futásszám, szórás- és
    szignifikancia-szabály és baseline-keret (S0) a P8 belépési feltétele; amíg nincs, a jelentés „NEM IGAZOLT”.

---

## 6. Munkacsomagok

Méret: S (≤ 1 nap ügynökmunka), M (1–3), L (3+); durva becslés, az első kapu mérése után kalibrálandó.
**D** = fejlesztői réteg, **P** = termékréteg (DG-00 után).

### D réteg

| WP | Tartalom | Méret | Függ |
|---|---|---|---|
| **D0** Előkészítés | SkillEvaluator vizsgálata (commit, licenc, függőségek, NOTICE); SkillSpector 3.14-kompatibilitás mérése izolált venv-ben; hash-zárolt függőséglista javaslat; port-vs-keep indoklás; skill-formátumok felmérése (H1); `licensing.md` sor(ok) | M | DG-10 |
| **D1** Intake + parser | helyi könyvtár és fájl; Git URL csak engedéllyel, letöltve a `cfa4-fetch` útján; hash, eredet, licencadat; korlátok (5. pont 1.); végrehajtás nélkül | M | D0 |
| **D2** Validációs motor (Tier 1) | struktúra, metaadat, technikai minőség, CFA4-kompatibilitás, **deklarált harness-kompatibilitás (statikus, az 1.0 8. pont alap része, B3)**; módok: Quick Check, Full Validation, Security Only, Compatibility Only, Revalidation; offline | M | D1 |
| **D3** Biztonsági adapter | a SkillSpector wrapper beágyazása; severity-normalizálás; finding-leképezés; verzió- és lefedettség-rögzítés; `INCOMPLETE` kezelés; a kézi forrásáttekintés kötelező lépése | M | D2 |
| **D4** Quality Gate + audit | 7. pont szerint; verziózott policy-fájl; felülbírálás explicit megerősítéssel; `cfa4_audit` adapter | M | D3 |
| **D5** Jelentés + fájl-registry | közös JSON-séma, Markdown; verziózott eredménytár; újravizsgálási triggerek (hash, deklarált eszköz/MCP, scanner- vagy szabályverzió) | M | D4 |
| **D6** Korpusz és tesztek | inert, szintetikus biztonsági korpusz; unit, integrációs, offline, fuzz; CI a címkés teljes futásra | M | D2–D5 |

### 6a. D2–D5 kidolgozása (jóváhagyásra)

A D0 és D1 kész. Az alábbi a D2–D5 munkacsomagok részletei, a P réteg jóváhagyott részterve (FINAL 1.0, 2. pont: D→P szerződés) figyelembevételével.

#### 6a.2 D2 – Validációs motor (Tier 1)

**Belépő igék:** `validate <id|path> --mode quick|full|security|compat|revalidate`. A `path` megadása először importál (D1).
**Kimenet:** a D5 jelentés egy szakasza (`validation`), a finding-ek a közös sémában (5. pont).

**Szabálykatalógus** (azonosító → súlyosság; a katalógus verziózott, `rules_version` a jelentésben; a pontos lista a kódban, itt a családok):

| Család | Mit néz | Példák (severity) |
|---|---|---|
| `STR` struktúra | `SKILL.md` megléte és mérete, üres/duplikált fájl, törött belső hivatkozás, nem támogatott struktúra (pl. plugin-manifest), futtatható fájl jelenléte | törött hivatkozás MEDIUM, duplikált fájl LOW, futtatási bit INFO→MEDIUM ha szkript is van |
| `META` metaadat | `name` (egyedi, kisbetűs-kötőjeles, egyezik a mappanévvel), `description` (nem üres, hossz), `license`, verzió/forrás, deklarált eszközök és jogosultságok (`allowed-tools` stb.), külső függőségek | hiányzó `name` HIGH, hiányzó `license` LOW |
| `FM` frontmatter | szigorú YAML-részhalmaz: ismétlődő kulcs, tabulátor, horgony/címke, nem lezárt, túl hosszú; a harness-eltéréseket tükrözi | ismétlődő kulcs HIGH (egy harness eldobja), tabulátor HIGH |
| `TECH` technikai minőség | trigger egyértelműsége, bemenet/kimenet megadása, túlzott hossz, ellentmondó vagy redundáns utasítás, hiányos lépés | csak statikus, heurisztikus; MEDIUM/LOW, **nem blokkol** |
| `COMPAT` CFA4-kompatibilitás | Linux/amd64, hálózatfüggés, helyi modell használhatósága, tiltott workflow (pl. CFA4-szabályt sértő), nem engedélyezett eszköz | tiltott eszköz HIGH, hálózatigény MEDIUM |
| `HAR` harness (statikus, B3) | betöltődik-e Claude Code / Codex / Copilot CLI / Hermes / OpenClaw / OpenCode / pi alatt; Claude Code csak `.claude/skills`-t olvassa | `NOT_LOADED` a használt harnessen HIGH, többin INFO |

**Frontmatter-feldolgozás (döntési pont D-Q1):** a stdlib-ben nincs YAML. Javaslat: **saját, szigorú részhalmaz-elemző** (skalárok,
idézett és blokk-skalárok `|`/`>`, egyszerű listák), amely minden más szerkezetet `FM_UNSUPPORTED` találattal jelez, soha nem találgat.
Ez egyezik a „hiányos vizsgálat nem PASS” elvvel, és nem hoz be függőséget. (Alternatíva: PyYAML a SkillSpector venv-ből alfolyamatban:
több függőség és folyamathívás, kevesebb pontosság a szigorúságról.)

**Módok:** `quick` = STR+META+FM; `full` = mind; `security` = csak a D3 adapter; `compat` = COMPAT+HAR; `revalidate` = `full` + összevetés
a korábbi jelentéssel (változott-e finding). A `quick` és a `full` hálózat, kulcs, GPU, Docker és modell nélkül fut.

**Elfogadás (FINAL 1.1 D2):** internet és modell nélkül lefut; minden szabályhoz pozitív és negatív teszt; hostile bemeneten (D1 korpusz) hibakód, nem pánik.

#### 6a.3 D3 – Biztonsági adapter

**D3.0 – verziófrissítés külön PR-ban (a D0 3. pontja):** a repó 2.13.2-es telepítője a hash-zárolt 2.13.7-re vált. A SkillSpector a
GitHub-kiadás kerekéből (SHA-256-tal ellenőrizve, ahogy a SkillEvaluator is teszi), a függőségei a `skillspector-2.13.7.lock` fájlból
`--require-hashes` mellett települnek; `pip check`; a `skillspector.md`, a teszt és a licenc-sor frissül; a `cfa4-skill-review` skill verdict-szabálya a
`analysis_completeness` mezőkre épül (a `SAFE` önmagában nem APPROVE). A telepítés **kifejezett parancs marad** (nincs automatikus letöltés).

**Adapter (`skillqa/scan.py`):**
- Futtatás alfolyamatban, szűrt környezettel, időkorláttal (`SKILLQA_TIMEOUT`), a kimenet méretkorlátos és JSON-sémával validált
  (`SKILLQA_OUTPUT_INVALID`); `--no-llm --fail-on-incomplete --format json`; hiányzó szkenner: `SCANNER_MISSING`.
- **Leképezés:** `issues[]` → közös finding (azonosító, kategória, severity normalizálva `CRITICAL/HIGH/MEDIUM/LOW/INFO`, fájl, sor, bizonyíték,
  javítás, `scanner`, `scanner_version`); `analysis_completeness.is_complete` és `status` → `coverage` (`complete|partial|none`) és `incomplete`.
- **Fail-closed:** részleges, hiányos vagy nem futott vizsgálat → `incomplete=true` → a gate legfeljebb REVIEW; nem lehet PASS/WARN.
- Az OSV.dev online ellenőrzés függőségneveket küldhet: alapból **kikapcsolt/nem engedélyezett**, külön kapcsolóval és a jelentésben jelezve; offline → `partial`, tehát REVIEW.
- **Kötelező kézi forrásáttekintés (FINAL 1.1 §7):** a `scan` mellett egy **áttekintési tanúsítvány** (`review` rekord: ki — `os_user` vagy `agent`,
  mikor, verdikt APPROVE/CAUTION/REJECT, jegyzet, a skill `input_sha256`-ja) kerül a registrybe. A tanúsítvány nélkül a kötelező ellenőrzés hiányzik → REVIEW.
  A `cfa4-skill-review` Claude Code skill ezt a rekordot a végén a belépőn át írja. A tanúsítvány a tartalomhoz kötött: új tartalom új áttekintést kér.

**Elfogadás:** hiányzó/részleges scan nem ad PASS-t; a szkenner verziója és lefedettsége a jelentésben; a korpusz minden kategóriáját jelzi vagy
dokumentáltan nem jelzi (false negative lista); a téves riasztás kezelése: csak kézzel, indokkal, a jelentésben látható kivétel (nincs automatikus baseline).

#### 6a.4 D4 – Quality Gate és audit

**Policy:** verziózott TOML a `config/dev/skillqa-policy.toml`-ban (`policy_version`), kategóriánként küszöbökkel; a szabályfájl változása a jelentésben
rögzített, és újravizsgálást indít. A kiértékelés **egy függvény** a D-ben (a P Rust oldala nem duplikálja).

**Kiértékelés (FINAL 1.1 §7 szerint):** kötelező ellenőrzések: intake/hash, STR+META+FM, SkillSpector teljes lefedettséggel, kézi tanúsítvány, COMPAT.
`INCOMPLETE` → REVIEW. BLOCK: CRITICAL finding vagy a policy tiltó kategóriái (credential-lopás, kiszivárogtatás, destruktív művelet, tiltott jogosultság, súlyos prompt injection).
WARN: csak LOW/MEDIUM, dokumentált; opcionális hiányzik. PASS: nincs HIGH/CRITICAL, nincs megmagyarázatlan MEDIUM.

**Állapotgép:** `imported` → `validated` → `approved`/`review`/`blocked`/`quarantined` → `active`/`disabled`. Parancsok (P-szerződés 4. pont): `import`, `validate`,
`scan`, `gate`, `activate`, `deactivate`, `quarantine`, `release`, `report`, `list`. Az `activate` csak `approved` (PASS/WARN) állapotból és `--confirm` mellett;
BLOCK-ból csak a policy kifejezett engedélyével, `--override-reason`-nel, auditsorral. A `release` mindig újravizsgálást ír elő. Az állapotváltozás a `state.jsonl`-ba megy (hozzáfűzve).

**Audit-adapter (döntési pont D-Q2):** a közös `cfa4_audit` (Python, `psycopg`, PostgreSQL) eseményt kér; a P-szerződés szerint auditköteles művelet
nem hajtható végre, ha a napló nem írható (`AUDIT_UNAVAILABLE`). Ez a D rétegben PostgreSQL-t jelentene minden állapotváltozásnál. Javaslat az ésszerű felosztásra:
- **auditköteles (fail-closed):** `gate` döntés rögzítése, `activate`, `deactivate`, `quarantine`, `release`, felülbírálás. Ezek a skill *ügynöki kitettségét* érintik.
- **nem auditköteles, helyi naplóval:** `import`, `validate`, `scan`, `review`: tartalomcímzett, ismételhető jelentésrekordok, nem változtatják a kitettséget.
  Ha a napló elérhető, ezekről is íródik esemény (best effort), de hiánya nem akadály.
- Az adapter `cfa4_audit`-ot lustán importálja, a DB-kapcsolatot a CFA4 szerinti konfigurációból (`db.toml`) veszi; DB nélkül az auditköteles igék `AUDIT_UNAVAILABLE`-t adnak,
  az olvasó igék (`list`, `report`, `validate`, `scan`) működnek (DB nélküli út).
- A `actor_kind`: `os_user` kézi hívásnál, `agent` ha a hívó így jelzi (`--actor agent`), `system` automatikus újravizsgálatnál. Identity (M2) nélkül nincs jogosultsági szint; a felülbírálás explicit megerősítés + auditsor.

**Elfogadás:** kritikus finding esetén az aktiválás blokkolt; felülbírálás auditsort hagy, audit nélkül nem megy; DB nélkül az olvasó igék működnek; policy-verzió a jelentésben.

#### 6a.5 D5 – Jelentés, fájl-registry, újravizsgálási triggerek

**Jelentés** `cfa4.skillqa.report/1` (JSON Schema a repóban: `docs/development/skillevaluator/schemas/cfa4.skillqa.report.v1.schema.json`; a P1 ezt tölti be és ellene validál):
`report_id`, `input_sha256`, `origin`, `created_at` (UTC), `policy_version`, `rules_version`, `scanner{name,version,commit_or_wheel_sha256}`, `coverage`, `incomplete`,
`mandatory_checks[{name,status}]`, `review{…}|null`, `findings[{id,category,severity,file,line,rationale,risk,fix,scanner,scanner_version}]`, `harness[{harness,status}]`, `gate`, `state`, `notes[]`.
A **hostile adat** elve: a finding szövegei méret- és vezérlőkarakter-szűrtek a jelentésbe írás előtt; a GUI további védelme a P3-ban van.
**Markdown** jelentés ugyanebből generálva (`report --format md`), a skill-eredetű szöveg kódblokkban/idézetként, nem formázásként.

**Registry:** a D1 elrendezés + `reports/<report_id>.json` (hozzáfűzés, nem felülírás). A P a registryt Rust oldalról csak olvassa.

**Újravizsgálási triggerek (FINAL 1.1 D5):** `input_sha256` változás (új tartalom = új registry-bejegyzés), `rules_version`, `policy_version`, szkenner-verzió, új deklarált eszköz/MCP.
Parancs: `list --stale` mutatja, melyik jelentés elavult; `validate --mode revalidate` újraszámol és összevet. Automatikus aktiválás újravizsgálat után nincs.

**Elfogadás:** minden finding minden kötelező mezővel; a séma ellen a P1 és a tesztek validálnak; új verzió újraértékelést kér; a `state.jsonl` csak nő.

#### 6a.6 Tesztelés, korpusz, CI (D6 előkészítése)

- **Szintetikus, inert korpusz** `python/tests/skillqa_corpus/` alatt: minden minta szöveg, futtathatatlan, jelölt (`# CORPUS: inert`); kategóriák a FINAL 1.1 §8 szerint, plusz az értékelő elleni injekció (scanner és Claude-felülvizsgáló ellen). A korpusz nem tartalmaz valós titkot vagy működő kizsákmányolást.
- Unit, integrációs (import→validate→scan→gate→audit), offline, mutációs fuzz a frontmatter- és a borítékparserre, `catch_unwind`-megfelelő: a belépő minden bemenetre boríték.
- CI: `ruff`, `mypy` strict (új fájl átmegy), `pytest`; a SkillSpector-tesztek (D3) csak ha a kifejezett telepítés megvan, különben `skipped` jelzéssel, **nem** zöld bizonyítékként (`SKIPPED` nem siker); általános CI-kapuba nem kerül.
- Kockázatos PR (CodeRabbit kell, §2.9): `.claude/` (a `cfa4-skill-review` módosítása), a `config/dev/…` policy és az `install-skillspector.sh` változása — ezeket külön PR-ban, a kérés és a jelölés szerint.

#### 6a.7 Döntési pontok (D-Q1…D-Q7)

**István a D-Q1…D-Q7 pontokra adott javaslatokat elfogadta (2026-11-29).** A teljes tervet István 2026-11-29-én jóváhagyta.

| # | Mit kérek | Miért | Javaslatom |
|---|---|---|---|
| **D-Q1** | A frontmatter szigorú részhalmaz-elemzője a stdlib-ben (nincs YAML-függőség); minden nem támogatott szerkezet `FM_UNSUPPORTED` találat | nincs új függőség, nincs találgatás; a hiányos vizsgálat nem PASS | ELFOGADNI: nincs új függőség, és a hiányos vizsgálat sosem PASS; PyYAML-alternatíva több függőség, kevesebb szigor. |
| **D-Q2** | Az auditköteles igék (gate, activate, deactivate, quarantine, release, felülbírálás) fail-closed `cfa4_audit`-tal; az `import/validate/scan/review` nem auditköteles (best-effort esemény) | a D réteg így PostgreSQL nélkül is használható a vizsgálatra, de az aktiválás nem megy naplózás nélkül; ez **pontosítja** a P-szerződés „minden mutáló parancs auditál” sorát | ELFOGADNI: így a vizsgálat PostgreSQL nélkül is megy, de aktiválás naplózás nélkül nem; a P-szerződés sora pontosodik. |
| **D-Q3** | A `state.json` helyett `state.jsonl` (a D1-ben már így) a P-szerződésben is | JSON-tömb nem fűzhető hozzá átírás nélkül; a P1 olvasója soronként olvas | ELFOGADNI: a D1 kódja már így működik; visszaállítás `state.json`-ra átírást jelentene, ami a hozzáfűzhetőséget rontja. |
| **D-Q4** | **Kötelező kézi áttekintési tanúsítvány** (`review` rekord) a tartalomhoz kötve; nélküle a gate REVIEW | a FINAL 1.1 §7 „kézi forrásáttekintés” kötelező ellenőrzésének gépi nyoma | ELFOGADNI: a FINAL 1.1 §7 kötelező kézi áttekintésének gépi nyoma; nélküle csak REVIEW lehet. |
| **D-Q5** | D3.0: a SkillSpector 2.13.2 → 2.13.7 frissítés és a hash-zárolt telepítés **külön, kockázatos (`.claude/`, telepítő) PR-ban**, CodeRabbit-tel, mielőtt a D3 adapter épül rá | a `skillspector.md` előírja az új verzió külön felülvizsgálatát | ELFOGADNI: külön PR-ban frissítjük a SkillSpectort (2.13.7 kell a SkillEvaluatorhoz, a lock kész), így a kockázatos változás elszigetelt. |
| **D-Q6** | Új hibakódok a P-szerződés 2.5 listájához: `SKILL_IO_ERROR`, `SKILLQA_BAD_ARGUMENTS`, `SKILLQA_INTERNAL`, `SCAN_TIMEOUT` helyett a meglévő `SKILLQA_TIMEOUT` | a D1-ben már használatban; a P1 fordítási listája bővül | ELFOGADNI: a D1 már használja; a P1 fordítási listája egyszer bővül. |
| **D-Q7** | OSV.dev online ellenőrzés alapból kikapcsolva (offline `partial` → REVIEW); bekapcsolás külön kapcsolóval, jelezve | a függőségnevek elhagyhatják a gépet (VISION 2.3) | ELFOGADNI: a függőségnevek nem hagyják el a gépet alapból; offline eredmény `partial` → REVIEW. |


### P réteg (DG-00 = „P is”)

| WP | Tartalom | Méret | Belépési feltétel |
|---|---|---|---|
| **P1** Engine-parancsok + CLI/MCP | `skill.*` parancsok, automatizálási azonosítók | M | D5; rétegszabályok (`cargo xtask layers`) |
| **P2** PG-registry | `skills` séma, migráció, DB nélküli út megmarad | M | PG-3 kész |
| **P3** Qt6 felület | registry, részletek, biztonság, kompatibilitás, import/vizsgálat, review-sor, karantén; `i18n/` | L | P1; Qt6-átállás állapota (QT6-FINISH-001) |
| **P4** Harness-profil | Claude Code és MCP (tényleges útvonalak); többi `NOT_TESTED`; ThinkRail/Pi `UNSUPPORTED` amíg szünetel | S | P1 |
| **P5** Deduplikáció | exact (hash), lexikális (MinHash/n-gram, modell nélkül); kapcsolatok: DUPLICATE, SIMILAR, OVERLAPPING, DEPENDENCY, CONFLICT, COMPLEMENTARY, REPLACEMENT_CANDIDATE; törlés/összevonás csak jóváhagyással | M | P2 |
| **P6** Szemantikus dedup | a Media Intelligence beágyazó rétegével; modellverzió-követés | M | PG-4 és P10 döntés |
| **P7** Sandbox-profil | `skill-eval-host` a `cfa4-sandbox`-ban; erőforráskorlát-mechanizmus (H2) | M | SECURITY-001 B3/B7; DG-04 H2 |
| **P8** Tier 3 | baseline vs skill futtatás; mérőszámok; reprodukálható konfiguráció; minimális futásszám és szórás (3 futás/feltétel kezdetnek, a kapuban véglegesítendő) | L | P7, COST-GATE-001 S2, DG-06/07 |
| **P9** Skill Lift jelentés | összehasonlítás, regresszió, költségváltozás; egyetlen futásból/modellből nincs általános állítás | M | P8 |

### Elfogadási kritériumok

- **D1:** skill végrehajtás nélkül importálható; hibás/ellenséges csomag hibakóddal elutasított; hash és eredet rögzített.
- **D2:** a Quick Check és a Full Validation internet, API-kulcs, GPU, Docker és modell nélkül lefut.
- **D3:** hiányzó vagy részleges scan → `INCOMPLETE`, soha PASS/WARN; a scanner verziója a jelentésben.
- **D4:** kritikus finding esetén az aktiválás blokkolt; a felülbírálás auditsort hagy; policy-verzió a jelentésben.
- **D5:** a jelentés minden finding-re tartalmaz azonosítót, kategóriát, severity-t, fájl/sort, indoklást, javítási javaslatot,
  scanner-verziót; új verzió újraértékelést indít.
- **D6:** a tesztkorpusz minden kategóriát lefed; a fuzz-futás pánik nélkül; offline teszt zöld.
- **P2 (korábban WP-01):** verziózott, visszakereshető tárolás; DB nélkül is működik a D5 fájl-registry.
- **P3:** az alapfunkciók a Qt6 GUI-ban, külön alkalmazás nélkül; minden widgetnek automatizálási azonosítója.
- **P5:** exact és lexikális duplikáció kimutatható, törlés nélkül.
- **P7:** a futtatás nem megy ellenőrizetlen hoston; ha a védelem hiányzik, a Tier 3 nem indul (`NOT_AVAILABLE`), a jelentés jelzi.
- **P8/P9 (korábban WP-12, 13):** a futás minden paramétere (ügynök, modell+verzió, skill-, dataset-verzió, prompt, eszköz- és
  sandbox-konfiguráció, idő, eredmény) rögzített; az eredmény reprodukálható.
- **Audit (korábban WP-14, 15):** minden állapotváltozás a `cfa4_audit`-ban; a meglévő Claude Code-útvonal, az MCP és a repó
  skillei működése nem sérül (regressziós ellenőrzés).

---

## 7. Quality Gate (egységesített)

**Kötelező ellenőrzések** (hiányuk → `INCOMPLETE` → REVIEW): intake/hash/eredet, struktúra- és metaadat-validáció,
SkillSpector-vizsgálat teljes lefedettséggel, kézi forrásáttekintés, CFA4-kompatibilitás.
**Opcionális:** Tier 2, Tier 3, harness-futtatás, LLM-alapú elemzés (hiányuk → WARN-ot adhat, ha minden más teljes és tiszta).

| Állapot | Mikor | Megfelel a repó skilljében |
|---|---|---|
| **PASS** | kötelező ellenőrzések teljesek; nincs HIGH/CRITICAL; nincs megmagyarázatlan MEDIUM; eredet és verzió rögzített | APPROVE |
| **WARN** | minden kötelező teljes; csak LOW/MEDIUM, ismert, dokumentált; opcionális hiányzik | (új) |
| **REVIEW** | `INCOMPLETE`; ismeretlen eredet; nem egyértelmű jogosultság; potenciális adatküldés; ellentmondó utasítás; nem egyértelmű kritikus finding | CAUTION |
| **BLOCK** | veszélyes kód; credential-lopás vagy kiszivárogtatás gyanúja; destruktív művelet; tiltott jogosultság; súlyos prompt injection; rosszindulatú workflow | REJECT |

Szabályok: a policy konfigurálható, verziózott, kategóriánként; a felülbírálás csak explicit megerősítéssel és auditsorral, nem
észrevétlenül; CRITICAL felülbírálása csak, ha a policy kifejezetten engedi. Az „Identity” szintű jogosultság az M2-vel jön.

**Registry-állapotgép:** `imported` → `validated` → (`approved` | `review` | `blocked`/`quarantined`) → `active` / `disabled`.
Importáltból aktív csak a gate-en és külön felhasználói művelettel lehet.

---

### 7a. A belső következetlenségek javítása (B1–B7)

| # | Javítás a végleges tervben | Hol |
|---|---|---|
| B1 | Kötelező és opcionális ellenőrzések külön listája; a hiányos kötelező vizsgálat `INCOMPLETE` → REVIEW, soha PASS/WARN; WARN csak teljes kötelező vizsgálat mellett | 7. pont |
| B2 | **Offline, modell nélkül:** import, parser, hash, statikus validáció, helyi scan, policy, jelentés, registry, **exact és lexikális deduplikáció**. **Modell + PG-4 kell:** szemantikus deduplikáció (P6). Hálózat nélkül nem elérhető vizsgálat nem vált észrevétlenül online módba, hanem `INCOMPLETE` | P5/P6, 5. pont |
| B3 | A deklarált (statikus) harness-kompatibilitás a Tier 1 része (D2); a tényleges futtatásos harness-ellenőrzés Tier 3-hoz kötött (P8); a harness-profil (P4) csak a ténylegesen létező útvonalakra | D2, P4, P8 |
| B4 | A közös jelentés-séma a D5-ben, az audit-adapter a D4-ben, vagyis P0-szintű, a Tier 1 előtt/mellett készül; a GUI-nézet (P3) később | 6. pont |
| B5 | Registry-állapotgép: `imported` → `validated` → `approved`/`review`/`blocked`/`quarantined` → `active`/`disabled`; importáltból aktív csak gate-en és külön felhasználói művelettel | 7. pont |
| B6 | A „külön jogosultság” helyett M1-ben explicit megerősítés + auditsor; az Identity-alapú jogosultság az M2-vel | 7. pont |
| B7 | Státusz: „jóváhagyásra vár” (nem „KÉSZ”); a nyitott kapu (DG-10) a fejlécben szerepel | fejléc |

## 8. Tesztelés és CI

- **Unit:** parser, hash, metaadat, policy, finding-leképezés, pontozás, jelentés. **Integrációs:** import→validáció→scan→gate→audit.
- **Biztonsági korpusz** (inert, szintetikus; futtathatatlan; jelölt; a CodeQL/Semgrep-kivételek dokumentáltak): tiszta és hibás
  skill, prompt injection, rejtett utasítás, credential-hozzáférés, kiszivárogtatás, jogosultság-emelés, destruktív parancs,
  rosszindulatú függőség, MCP tool poisoning, hamis metaadat, hibás útvonal, túlzott jogosultság, **az értékelő elleni
  injection** (a scanner és a Claude-felülvizsgáló ellen). Az SK-F1 és a két meglévő skill vizsgálati jegyzőkönyve valós minta.
- **Fuzz/mutáció** a parserre (`catch_unwind`/pytest-hypothesis megfelelő); **offline teszt** hálózat nélkül; **teljesítmény** a
  referenciagépen korlátozott futással.
- **CI:** az automatikus PR-ellenőrzés marad a `cargo-check`; Python: `ruff`, `mypy` strict (új fájl átmegy), `pytest`; a
  teljes futás `cfa4-full-validation` címkére. A SkillSpector nem kerül általános CI-kapuba, amíg nincs hash-zárolva.
- **Regresszió:** a Claude Code-útvonal, az MCP-szerver (`cfa4-cli mcp`), a repó meglévő skillei és az audit/`cfa4_devtools` tesztjei változatlanok.

---

## 9. Kockázatok (frissítve)

| Kockázat | Szint | Kezelés |
|---|---|---|
| SkillSpector 3.14-kompatibilitás, natív YARA-build | Magas | izolált venv; D0 mérés; 3.13 a validált alap; scanner subprocess |
| Scanner false negative | Magas | kötelező kézi forrásáttekintés; fail-closed; többrétegű vizsgálat |
| Scanner false positive | Közepes | finding-review, dokumentált kivétel (baseline csak kézzel) |
| Prompt injection az értékelő ellen | Magas | skill = adat; `--no-llm` alap; az LLM-elemzés külön engedéllyel |
| Hash-zárolatlan tranzitív függőség | Magas | D0: zárolt lista; termékbe csak ezzel |
| Tier 3 költség (fizetős hívás) | Magas | COST-GATE-001 S2 előtt tiltott; helyi modell; opt-in |
| Nem reprodukálható/szórt Tier 3 eredmény | Magas | minimális futásszám, szórás, baseline (S0) |
| Sandbox hiánya/erőforráslimit | Magas | `cfa4-sandbox` + H2 döntés; fail-closed |
| Automatikus aktiválás | Magas | import ≠ aktiválás; gate; audit |
| Skill-összevonás hibája | Magas | csak jóváhagyással; nincs automatikus törlés |
| Hatókör-szivárgás (új termékterület VISION nélkül) | Közepes | DG-00; D réteg előbb |
| Ütközés az AI-registryvel / DATA-PG sémával | Közepes | külön név és séma; térkép-módosítás jóváhagyással |
| Korpusz-tartalom riasztja a CI-t / CodeRabbitet | Közepes | inert minták; kockázatos-PR eljárás |
| Registry-méret, indexelés | Alacsony | fájl-registry D-ben; PG-index P-ben |

---

## 10. Sorrend és belépési feltételek

| Fázis | Tartalom | Belépés |
|---|---|---|
| **F0** | Jóváhagyás: DG-00, DG-03, DG-08, DG-10 | ez a dokumentum |
| **F1** | D0 | F0 |
| **F2** | D1 → D2 → D3 | D0 kész |
| **F3** | D4 → D5 → D6 | D3 kész |
| **F4 – P-előkészítés** | P réteg részletterve (parancsok, séma, GUI-vázlat); a P indulása eldöntve (DG-00 = D + P), az ütemezés a belépési feltételektől függ | F3 kész |
| **F5** | P1, P4; P2 | F4; P2-höz PG-3 |
| **F6** | P3 (Qt6) | P1; QT6-FINISH-001 állása |
| **F7** | P5; később P6 | P2; P6-hoz PG-4 |
| **F8** | P7; majd P8–P9 | SECURITY-001 B3/B7, COST-GATE-001 S2, DG-04 (H2), DG-06, DG-07 |

**Viszony a `docs/roadmap.md`-hez:** a D réteg (F1–F3) eszközfejlesztés, nem a termék roadmap-fókusza; a P réteg
indulását (F5-től) a roadmap aktuális fókusza és a belépési feltételek szabják; az ütemezést a gazda és a tulajdonos hangolja
össze, a terv nem foglal le gépidőt vagy ügynökórát.

---

## 11. Végrehajtás a CFA4 folyamatai szerint

- **Projekthatár** (`coordination.md` §2.8): a munka ebben a projektben marad; átfedés a DATA-PG-001, SECURITY-001, AUDIT-001,
  Media Intelligence és DEV-AI-ORCHESTRATION terveivel **jelzendő** (a „DATA-PG sématérkép” és a „SECURITY-001 B7” módosítása
  az ő projektjeiket érinti, ezért a tulajdonos és a gazda együtt dönt).
- **Terv helye:** jóváhagyásig ez a két Markdown-fájl a projektmappában. A repóba vitel (`docs/plans/CFA4-SKILLEVALUATOR-001-…md`,
  `docs/coordination.md` §2.11) a jóváhagyás után a tulajdonos döntése; PR-t én nem nyitok.
- **Módosuló repófájlok (jóváhagyás után, külön PR-okban):** `docs/licensing.md` §5 (SkillEvaluator-sor, ha lesz kódátvétel),
  `docs/development/skillspector.md` (D réteg bővítés), `docs/plans/CFA4-DATA-PG-001-1.0.md` §4.2 (`skills` séma, csak P2-nél),
  `docs/audit/README.md` (tartalomjegyzék), `i18n/*.tsv` (P3), `VISION.md` §5 (új terület: skill-kezelés, E4 döntés).
- **Kockázatos PR** (CodeRabbit kell, §2.9): `.claude/` vagy `AGENTS.md`/`CLAUDE.md` módosítása, a `crates/sandbox` profilja, a
  `deny.toml`, a `.github/workflows` biztonsági vagy jogosultsági módosítása.
- Fejlesztés előtt: saját ág friss `main`-ből, egy PR = egy téma, „Ready for review”, a beolvasztás a gazdáé; `Munkamenet:` sor;
  kész PR-okra a „Gazda: …” issue a beolvasztandó listával. Tervmódosítás megállítja a munkát a jóváhagyásig (§2.10).

---

## 12. Tulajdonosi döntések (korábban nyitott kérdések, javaslattal)

**István a javaslatokat elfogadta (2026-11-28; újra megerősítve 2026-11-29).**

1. **DG-00:** ~~csak D réteg, P feltételesen~~ → **módosítva: D + P, termékrész (2026-11-28).** ELFOGADVA.
2. **DG-04 (erőforráskorlát):** CPU/memória/idő-korlát a `skill-eval-host`-hoz: felhasználói systemd-scope vagy rlimit? Javaslat: D0-ban mérés után. **ELFOGADVA.**
3. **DG-02:** ~~termékrész csak P3 után~~ → **módosítva: termékrész (2026-11-28)**, a 3. pont feltételeivel (hash-zárolás, külön folyamat, csomagolás, mérés). ELFOGADVA.
4. **VISION §8:** felhős szolgáltató kivételesen megengedett-e? Javaslat: marad „nem”, így DG-06 helyi modellre szűkül. **ELFOGADVA.**
5. **Skill-formátumok köre:** csak Claude/`.agents` skillek, vagy Codex/Copilot is? Javaslat: első körben csak az első. **ELFOGADVA.**
6. **SkillEvaluator** licenc és kód: D0 vizsgálja; kell-e addig is bármilyen átvétel? Javaslat: nincs, csak funkcionális minta. **ELFOGADVA.**
7. **Terv helye jóváhagyás után:** `docs/plans/` PR-rel (a §2.11 szerint) vagy csak projektmappa? Javaslat: a §2.11 szerint a repóba, a te jóváhagyásod után, és te hívod a gazdát. **ELFOGADVA** (István: jóváhagyás és véglegesítés után a `docs/plans/` mappába kerül).

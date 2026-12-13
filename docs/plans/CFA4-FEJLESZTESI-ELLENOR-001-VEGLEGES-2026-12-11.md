# CFA4 fejlesztési ellenőr: állapotfelmérés és hiánytábla (2026-12-11)

Állapot: **JÓVÁHAGYVA és végleges** (István, 2026-12-11, „jóváhagyom és véglegestsd"). A megvalósítás ezen terv szerint, újabb tervezés nélkül halad; P3 feltételes. Nyitott döntések alapértelmezése: Dependabot marad, Clippy a címke mögött, Socket csak npm bevezetése után, a kiterjesztés az editorra és az AI_modules-re (sdk: P0 aggregátor + Bandit, ha István kéri).

Mit néztem meg: a kért specifikáció (egységes, többnyelvű PR-kapu) összevetése az öt repó tényleges `.github/workflows`, `dependabot.yml`, `.semgrep/`, `deny.toml`, `pyproject.toml` fájljaival és a GitHub ruleset-ekkel (2026-12-11, `main`). Az emlékeztető jegyzet állítását („#18–#22 beolvasztva") ellenőriztem: a `cfa4-gate.yml` és `cfa4-security.yml` valóban megvan, de a repók azóta változtak (lásd 1. pont).

## 1. Repónként a valós állapot

| Repó | Tartalom (nyelv) | Kapu / ellenőrzés | Kötelező státusz (ruleset) |
|---|---|---|---|
| **CFA4-editor** (a fő repó; korábban CinemaFundArchitecture4, ide költözött) | 2810 Rust, 367 Python, 7 C + 2 C++ (`workers/*`, oracle-ok), 1 JS (`crates/expr/src/prelude.js`), 0 QML, 0 npm/Yarn | `cfa4-gate` (rustfmt, cargo-deny, Ruff, mypy strict + ratchet, actionlint, zizmor), `cfa4-security` (Semgrep 4 saját szabály, OSV report-only), `codeql.yml` (rust, python, actions, security-extended, build-mode none), Clippy csak `ci-linux.yml`-ben a címke mögött | **csak `cargo-check` és `full-validation-gate`; a `cfa4-gate` NINCS köztük** |
| **CFA4-AI_modules** | Rust 2575, Python 317; a gate/security workflow-k az editorral közösek, plusz `agents-core` job | ugyanaz + `agents-core` | `cfa4-gate` kötelező |
| **CFA4-sdk** | 5 Rust, 8 Python | `ci.yml` (fmt, clippy -D warnings, test, cargo-deny, Ruff, actionlint, zizmor), `security.yml` (CodeQL rust/python/actions, OSV report-only) | nincs kötelező ellenőrzés a ruleset szerint |
| **CFA4-private** | csak dokumentum (SMPTE-hivatkozások) | nincs workflow | nincs |
| **CFA--ffmpeg** | csak `release.yml` | nincs minőségi kapu | nincs |

Fontos eltérés a specifikációtól: **a kódállomány nem olyan, amilyet a specifikáció feltételez.** Qt-kód Pythonban (PySide6) van; nincs Qt C++ és nincs QML, nincs `package.json`, `yarn.lock`, `package-lock.json`. Az egyetlen JS fájl egy Rust-ba ágyazott, motorban futó futásidejű szkript. Ezért a Clazy, qmllint, npm audit, Yarn, Socket ma nem találna semmit; ezeket **feltételes („jelenik meg, akkor fut") modulnak** javaslom, nem azonnali kötelezőnek.

## 2. Hiánytábla eszközönként és nyelvenként

Jelölés: ✅ megvan és blokkol · 🟡 megvan, de nem blokkol / részleges · ❌ hiányzik · ➖ ma nincs mit vizsgálni (feltételes).

| Terület | Eszköz | Állapot | Megjegyzés |
|---|---|---|---|
| Rust | rustfmt | ✅ | gate |
| Rust | Clippy | 🟡 | tulajdonosi döntés (2026-11-04): nem fordít automatikusan PR-on, csak címkére (`cfa4-full-validation`); a specifikáció „kötelező" itt a `full-validation-gate`-en át teljesül. Az editorban a `cargo-check` az egyetlen automatikus fordítás (R6.2) |
| Rust | cargo-deny (licenc, forrás, advisories) | ✅ | gate, nightly is |
| Rust | CodeQL | 🟡 | fut PR-on, de nem kötelező, nem része a `cfa4-gate`-nek |
| Rust, Python, Actions | Semgrep | 🟡 | csak 4 saját szabály (loopback, shell, unsafe); nincs közösségi szabálycsomag (rust/python/c), nincs Python/PySide6-specifikus szabály |
| Python | Ruff check | ✅ | |
| Python | Ruff format | 🟡 | report-only (93 formázatlan fájl); AI_modules-ben már blokkoló, az editorban nem |
| Python | Mypy | ✅ | strict + csak-csökkenő kivétellista |
| Python | **Bandit** | ❌ | nincs sehol |
| Python | CodeQL | 🟡 | nem kötelező |
| Python | pip függőség-hash, licenc | 🟡 | `--require-hashes` megvan; Python-licencvizsgálat és pip-audit nincs |
| C/C++ | **Cppcheck** | ❌ | 9 fájl (7 C, 2 C++) |
| C/C++ | **Clang-Tidy / Clang Static Analyzer** | ❌ | a `workers/*` CMake-es, az oracle C fájlok önállók; fordítási adatbázis kell |
| C/C++ | **CodeQL c-cpp** | ❌ | a matrix nem tartalmazza |
| C/C++ | **Semgrep c** szabályok | ❌ | |
| Qt C++ | Clazy | ➖ | nincs Qt C++ |
| Qt QML | qmllint | ➖ | nincs `.qml` (a Qt GUI Python/Widgets, R5.7 szerint) |
| Qt Python | PySide6 tiltólista (PyQt5/6, `exec_()`, `QDesktopWidget`) | 🟡 | Ruff `banned-api` részben fedi; Semgrep szabály még nincs |
| JS/TS | ESLint, typescript-eslint, tsc | ➖ | 1 JS fájl, 0 TS; nincs `package.json`. Egyszerűen kezelhető: Semgrep/CodeQL javascript a fájlra |
| JS/TS | CodeQL javascript-typescript | ❌ | nincs a matrixban |
| npm/Yarn | `npm ci` / `yarn install --immutable`, `npm audit`, lockfile-egyezés, `ignore-scripts` | ➖ | nincs npm/Yarn projekt; modul csak a `package.json` megjelenésekor aktivizálódik |
| Függőségfigyelés | OSV-Scanner | 🟡 | report-only, nem blokkol, minden ökoszisztémát néz |
| Függőségfigyelés | Socket | ❌ | külső szolgáltatás/GitHub App; tulajdonosi döntés (adat- és jogosultságkérdés), npm hiányában ma tárgytalan |
| Függőségfrissítés | Renovate | ➖ | helyette Dependabot működik (cargo, actions, pip; hét napos hűtés, csoportosítás, nincs auto-merge). Renovate bevezetése külön app, nem javaslom; npm esetén a Dependabot `npm` ökoszisztémája elég |
| Függőségfrissítés | Dependabot `npm` blokk | ❌ | feltételes, npm megjelenésekor |
| PR-jelzés | **reviewdog** | ❌ | a Ruff `--output-format=github` és a SARIF-feltöltés már ad sor-szintű jelzést; reviewdog értéke kicsi, és nem elemző |
| Összegzés | `cfa4-gate` aggregátor | 🟡 | csak PASS/FAIL; a specifikáció „REVIEW REQUIRED" állapota nincs; Semgrep, CodeQL, OSV nincs benne |
| PR-blokkolás | Kötelező státusz | ❌ | **az editorban a `cfa4-gate` nem kötelező** (az AI_modules-ben igen); sdk-ban semmi sem az |
| Eredmény-megőrzés | SARIF + artifact | 🟡 | SARIF a code scanningben (Semgrep, CodeQL); a cargo-deny/OSV kimenet csak a futás összegzésében |
| Hamis pozitívok | dokumentált kezelés | 🟡 | cargo-deny: indokolt ignore-ok a `deny.toml`-ban; Semgrep/CodeQL/Bandit: nincs közös, indokot követelő eljárás és ellenőrzés |
| Izolált CI | GitHub-hosted runner, `persist-credentials: false`, zizmor, a self-hosted release runner kizárva | ✅ | npm `ignore-scripts` és hálózat-szűrés npm hiányában tárgytalan |
| Auto-javítás tilalma | nincs automatikus kódjavítás vagy függőségfrissítés | ✅ | Dependabot csak PR-t nyit, a beolvasztás a gazdáé; ezt a szabályt meg kell tartani az új modulokban (nincs reviewdog suggestion-autofix, nincs `--fix`) |
| Kód-duplikáció, komplexitás | jelentés | ❌ | „Jelentendő" a specifikációban; pl. `scc`/Clippy cognitive-complexity vagy Lizard, report-only |
| Regressziós / integrációs tesztek | | 🟡 | `full-validation-gate` (címkére) fedi; ez tulajdonosi döntés, nem változtatom |

## 3. Javasolt megvalósítási sorrend (jóváhagyásra)

Alapelvek: a „gyors, nem fordító" szabály marad (R6.2); csak GitHub-hosted runner; minden eszköz rögzített verzióval és checksummal/SHA-pinnel; új modul először report-only, a hamis pozitívok rendezése után blokkoló (külön, tulajdonos által jóváhagyott lépés); nincs automatikus javítás. Egy PR = egy téma (R1.6); a PR-ok „Ready for review", a beolvasztás a gazdáé, és egy „Gazda: …” issue sorolja fel őket.

**P0 (azonnal, kicsi, nagy hatás)**
1. **Az editorban a `cfa4-gate` kötelező státusz.** Ruleset-módosítás: tulajdonosi lépés, nem én végzem. A `cfa4-gate`-et az sdk-ban is érdemes bevezetni (a közös workflow másolata, saját ruleset).
2. **Hamis pozitív eljárás** (`docs/rules` vagy `docs/security-triage.md`): minden elfogadott találat indokkal, dátummal, felelőssel; Semgrep `nosem` / Bandit `nosec` / CodeQL szűrő csak indoklással; CI-ellenőrzés, hogy indok nélküli elnyomás nincs.
3. **Aggregátor bővítése**: `cfa4-gate` tartalmazza az új, blokkoló jobokat; kimenete PASS / FAIL / REVIEW REQUIRED (az utóbbi: report-only találat van, emberi átnézés kell, de nem blokkol).

**P1 (a hiányzó nyelvi lefedettség)**
4. **Bandit** (Python, rögzített verzió, `-c pyproject.toml`), először report-only + SARIF, aztán blokkoló.
5. **C/C++ csomag**: Cppcheck (nem fordít), CodeQL `c-cpp` `build-mode: none`, Semgrep c szabályok. Clang-Tidy a `workers/*` CMake-es célokra csak akkor, ha a fordítási adatbázis fordítás nélkül előállítható; különben a P2-be kerül (R6.2).
6. **Semgrep bővítés**: rögzített közösségi csomagok (rust, python, c) a CFA4 saját szabályai mellett, és új saját szabályok: PySide6/Qt6 tiltólista (PyQt5/6, PySide2, `exec_()`, `QDesktopWidget`), Python shell/`eval`/`pickle`.
7. **CodeQL**: `javascript-typescript` és `c-cpp` a matrixba; a CodeQL eredmény bekötése a kapuba (jelenleg csak tájékoztató).

**P2 (kiegészítők)**
8. **OSV-Scanner blokkoló**, ha új, javítható, magas súlyosságú találat van (az alapállapot a mostani találatok baseline-ja), egyébként REVIEW REQUIRED.
9. **Python licenc- és sérülékenységvizsgálat** (pip-licenses/pip-audit a rögzített lockfile-ra).
10. **Kód-duplikáció és komplexitás jelentés** (report-only, soha nem blokkol).
11. **reviewdog**: csak ha a P1 után is hiányzik a sor-szintű jelzés; megjegyzés-mód (`github-pr-review`), suggestion-autofix kikapcsolva.
12. **Eredmény-megőrzés**: a jelentések (cargo-deny, OSV, Bandit, Cppcheck SARIF) artifactként, rögzített megőrzési idővel.

**P3 (feltételes modulok, pontos eseményhez kötve; István jóváhagyta 2026-12-12)**
Állapot 2026-12-12: a `main` ágakon (editor, AI_modules, sdk, CFA--ffmpeg, CFA4-private) egyik feltétel sem teljesül, a modulok nem élesíthetők (nincs rajtuk teszt-bemenet). A „követett fájl" a git által tárolt fájl; vendorolt vagy `node_modules`/`target`/`.venv` alatti fájl nem számít. A `p3-triggers` job a `cfa4-gate`-ben figyeli a feltételeket (nem blokkol: REVIEW REQUIRED), és elhallgat, ha a modul-job megvan. A feltétel teljesülése után a modul az ugyanabban vagy a közvetlenül következő PR-ban készül el (egy téma, R1.6).
13. **JS/TS és npm/Yarn modul**. Feltétel: követett `package.json`, `package-lock.json`, `npm-shrinkwrap.json`, `yarn.lock`, `.yarnrc.yml`, `pnpm-lock.yaml` vagy `*.ts`/`*.tsx` fájl. Tartalom: `npm ci` / `yarn install --immutable` (rögzített Yarn-verzióval) `--ignore-scripts`-szel és hálózat nélküli buildlépéssel, lockfile-egyezés, `npm audit`/`yarn npm audit`, OSV a lockfile-ra, ESLint + typescript-eslint + `tsc --noEmit`, licenc, nem rögzített verziók jelzése, Dependabot `npm` blokk. A `crates/expr/src/prelude.js` (Rust-ba ágyazott szkript, `package.json` nélkül) nem indítja.
14. **Clazy és qmllint**. Clazy feltétele: követett C/C++ fájlban `#include <Q…>`, `Q_OBJECT` vagy `Q_GADGET`, `CMakeLists.txt`-ben `find_package(Qt6` / `Qt6::`, vagy követett `compile_commands.json`; a fordítási adatbázisnak fordítás nélkül elő kell állnia, különben a modul P2-be kerül (R6.2). qmllint feltétele: követett `*.qml`, `qmldir`, `*.qmlproject` vagy `.qmllint.ini`; rögzített Qt-verzióval, először report-only.
15. **Socket**. Feltétel: az npm/Yarn modul élesedett (az első `package.json` beolvasztva) **és** István külön jóváhagyja a külső szolgáltatást. A gép csak emlékeztet, nem telepít.

## 4. Nyitott döntések Istvánnak
1. Jóváhagyod-e a 3. pont sorrendjét és a P0–P2 tartalmát? (P3 feltételes.)
2. A `cfa4-gate` kötelezővé tétele az editorban (és sdk-ban): ruleset, ezt te teszed meg.
3. Maradjon-e a Dependabot a Renovate helyett? (Javaslat: igen, nincs auto-merge, nincs külön app.)
4. Socket: kell-e egyáltalán, tekintve hogy ma nincs npm/Yarn projekt?
5. Mely repókba terjesszem ki: csak az editor és az AI_modules (azonos workflow), vagy az sdk-ba is?
6. A Clippy marad a címke mögött (a 2026-11-04-i döntés szerint)? (Javaslat: igen.)

Nem érintem: a Clippy/teszt futtatási politikát, a ruleset-et, a Dependabot beolvasztási rendjét, és semmit nem olvasztok be a `main`-be.

## Változásnapló

| Dátum | Változás | Állapot |
|---|---|---|
| 2026-12-12 | P3 pontosítva: eseményhez kötött feltételek, `p3-triggers` jelzés a `cfa4-gate`-ben | jóváhagyva (István) |

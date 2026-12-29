# Statikus elemzés: találatok kezelése (hamis pozitívok)

Érvényes a `cfa4-gate`, a `cfa4-security` és a `codeql` eredményeire. Terv: [`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-FEJLESZTESI-ELLENOR-001-VEGLEGES-2026-12-11.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-FEJLESZTESI-ELLENOR-001-VEGLEGES-2026-12-11.md).

## Állapotok
- **FAIL**: egy blokkoló ellenőrzés bukott. A PR nem olvasztható be.
- **PASS, REVIEW REQUIRED**: csak report-only elemző (Bandit, Cppcheck) talált valamit. Nem blokkol, de a PR átnézésekor valakinek meg kell néznie a job összegzését.
- **PASS**: nincs találat.

Új elemző először report-only; blokkolóvá tenni a találatok rendezése után, külön tulajdonosi döntéssel lehet.

## Elemzők és súlyosságuk
| Elemző | Hatás PR-on |
|---|---|
| rustfmt, cargo-deny, Ruff, mypy, actionlint, zizmor, Semgrep, suppressions | blokkol |
| OSV-Scanner (`cfa4-security`, merge queue és `main`; PR-on 2026-12-24 óta nem fut) | blokkol, csak az új sérülékenységre |
| Bandit, Cppcheck, pip-audit, Python licencek | report-only: REVIEW REQUIRED |
| Lizard (komplexitás, duplikáció) | csak jelentés, soha nem jelez |

A jelentések artifactként 30 napig megmaradnak; a CodeQL és Semgrep SARIF a Security fülön.

## Elfogadott találat (hamis pozitív vagy vállalt kockázat)
Csak indokkal, a találat helyén, ugyanabban a sorban `reason: <miért biztonságos>`:

| Eszköz | Forma |
|---|---|
| Semgrep | `# nosemgrep: <szabály-id>  reason: ...` |
| Bandit | `# nosec B608  reason: ...` |
| Cppcheck | `// cppcheck-suppress <id>  reason: ...` |
| cargo-deny | a `deny.toml` bejegyzés `reason` mezője (már kötelező) |
| CodeQL | a találat elvetése a GitHub Security fülön, indoklással („false positive" / „won't fix") |

A `scripts/ci/check-suppressions.py` (a `cfa4-gate` blokkoló `suppressions` jobja) bukik, ha egy `nosemgrep`, `nosec` vagy `cppcheck-suppress` mellől hiányzik a `reason:`.

## Tilos
- Automatikus javítás (`--fix`, reviewdog suggestion, bot-commit) és automatikus függőségfrissítés jóváhagyás nélkül.
- Teszt kihagyása vagy elnyomás a kapu zöldítésére.

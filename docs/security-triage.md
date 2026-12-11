# Statikus elemzés: találatok kezelése (hamis pozitívok)

Érvényes a `cfa4-gate`, a `cfa4-security` és a `codeql` eredményeire. Terv: [`docs/plans/CFA4-FEJLESZTESI-ELLENOR-001-VEGLEGES-2026-12-11.md`](plans/CFA4-FEJLESZTESI-ELLENOR-001-VEGLEGES-2026-12-11.md).

## Állapotok
- **FAIL**: egy blokkoló ellenőrzés bukott. A PR nem olvasztható be.
- **PASS, REVIEW REQUIRED**: csak report-only elemző (Bandit, Cppcheck) talált valamit. Nem blokkol, de a PR átnézésekor valakinek meg kell néznie a job összegzését.
- **PASS**: nincs találat.

Új elemző először report-only; blokkolóvá tenni a találatok rendezése után, külön tulajdonosi döntéssel lehet.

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

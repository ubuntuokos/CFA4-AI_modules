# Pótlási terv: CFA4-AI_modules és az AI-részek (2026-12-06)

Állapot: **FINAL 1.0, JÓVÁHAGYVA (István, 2026-12-06)**. PR nélkül készült (R1.14a); kódot csak jóváhagyás után írok. Alapja: `CFA4_AI_modules_hianylista_2026-12-06.md` (jóváhagyott).

## Már eldöntött (István, 2026-12-06)

- Auro-3D (`crates/auro`, WP17) a CFA4-editorban marad (nem AI-modell).
- `objtrack` az AI-tárolóba költözik; a `mi` marad, mert a `cfa4-store` függ tőle.
- A 7 AI-terv a CFA4-editor `docs/plans/`-ben marad, és másolat kerül az AI-tároló `docs/plans/`-ébe.
- Az AI-tárolónak saját beolvasztási gazdája lesz.
- Előbb a #68 SYNC-1 és a #70 PLANS-1 olvadjon be (gazda: #69, #71).

## Lépések

| # | Lépés | Tároló | Állapot |
| --- | --- | --- | --- |
| L1 | `objtrack` átvétele + 7 AI-terv másolata | AI_modules | **Kész, PR #72 (draft)**, gazda-issue #73. A két piros ellenőrzés (cargo-deny, cfa4-gate) a `main`-en is piros, javítás a #61. |
| L2 | #68 SYNC-1 és #70 PLANS-1 beolvasztása | AI_modules | A gazdára vár (#69, #71); a #70 „blocked”, a #68 „unstable”. |
| L3 | #72 „Ready for review” | AI_modules | A #68, #70 beolvadása után, és ha a #61 zöldre javítja a CI-t. |
| L4 | `objtrack` törlése a CFA4-editorból (`crates/objtrack`, `Cargo.toml` sor, `docs/architecture.md`, hivatkozó tervek) | CFA4-editor | Csak a #72 beolvadása után; külön PR; István kifejezett kérése kell (60 nyitott PR). Előtte ellenőrzés: nincs más függő (jelenleg csak a README és a tervek hivatkoznak rá). |
| L5 | `docs/coordination.md` pótlása | AI_modules | Hiányzik. Alap: a CFA4-editor példány, kiegészítve az AI-tároló saját gazdájának szabályával. Külön jóváhagyás kell, mert szabályfájl. |
| L6 | AI-tároló beállítása (saját gazda, gazda-issue szabály, ágvédelem) | AI_modules | István állítja be; a leírás L5-be kerül. |
| L7 | `speech` / `tts` / `tts-text` kettősség rendezése | mindkettő | A #68 beolvadása után: diff a két példány között, jelentés md-ben, utána döntés (melyik az érvényes). |
| L8 | `mi` és a `cfa4-store` kapcsolata | CFA4-editor | Később, külön döntéssel: ha a `mi` is költözne, a `store/src/mi.rs` kötést át kell szervezni (pl. a `store` dönt a `mi`-függésről). Most nem teendő. |
| L9 | Az AI-tervek két példányának szinkronja | mindkettő | Másolat, nem forrás-összekötés: ha egyik változik, a másikat is frissíteni kell. Javaslat: az AI-tároló a forrás, a CFA4-editor a másolat (István döntse el). |
| L10 | Kód nélküli AI-részek (ADR 0008 F0–F6, `ai-models` #63, Qt AI-felület #60) | AI_modules | Az ADR szerint „kód még nincs”; a sorrend az AI-ütemtervben (#70). Nem része ennek a tervnek, csak követjük. |

## Sorrend

L1 (kész) → L2 → L3 → L5/L6 párhuzamosan → L4 → L7 → L9; az L8 és L10 külön terv szerint.

## Kockázatok

- A cargo-deny/cfa4-gate piros a `main`-en, így egyik AI-PR sem lehet zöld a #61 előtt.
- A CFA4-editorban 60 nyitott PR van (korlát 30): az L4 csak István kifejezett kérésével indul.
- Terv-másolat kettős karbantartása (L9).

## Kérdések Istvánnak

1. Jóváhagyod a sorrendet?
2. L9: melyik példány legyen a forrás (javaslat: az AI-tároló)?
3. L4 (objtrack törlése a CFA4-editorból): kéred, ha a #72 beolvadt?

## Rögzített döntések (István, 2026-12-06)

A pótlási terv minden javaslata elfogadva, beleértve: L9 a terv-példányoknál az AI-tároló a forrás, a CFA4-editor a másolat; L4 (objtrack törlése a CFA4-editorból) a #72 beolvadása után, István kifejezett kérésével (a 30-as PR-korláton felüli PR-okat István kérte). A sorrend: L1 (kész) → L2 → L3 → L5/L6 → L4 → L7 → L9; az L8 és L10 külön terv szerint.

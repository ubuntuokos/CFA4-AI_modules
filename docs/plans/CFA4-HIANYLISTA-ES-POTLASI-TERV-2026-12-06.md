# Hiánylista és pótlási terv: CFA4-editor, CineCert és SMPTE (2026-12-06) — FINAL 1.0

Állapot: **VÉGLEGES (FINAL 1.0), JÓVÁHAGYVA (István, 2026-12-06)**. PR nem készül belőle (R1.14a); jóváhagyás után kerül változatlanul a `docs/plans/` alá. Kódot jóváhagyásig nem írok.
Vizsgált tároló: `ubuntuokos/CFA4-editor`, `main` @ `f57c0347` (2026-12-06), 4167 commit, tehát nem sekély klón.

## 1. Folyik-e a munka a CFA4-editor tárolóban?

Igen. A `main` 2026-12-06-ig kap beolvasztásokat (#87, #54, #8 stb.). A számozás 116-nál tart. 60 nyitott PR van, ami az R1.11 szerinti 30-as korlát felett van. A nyitott „Gazda: …” issue-k között ott van a #113, #111, #109, #99, #97, #89, #77, #75, #71, #69.

- **#58** (nyitott, nem draft, nincs beolvasztva): „SMPTE-GAP-001” terv. A terv PR-ban van, ami **ellentétes az R1.14a-val**. Javaslat: a #58-at nem olvasztjuk be; jóváhagyás után a terv új, tiszta PR-ban kerül be, vagy a #58 tartalma a jóváhagyott szöveggel egyezzen meg. A #58-hoz nincs „Gazda” issue.
- **#59** (nyitott): SD-04 sztereó 3D DCP export. 21 fájl, kb. +610/−45 (`export`, `mxf`, `engine`, Qt export panel, tesztek). A terv jóváhagyása nélkül készült (R1.1/R1.2a); tartalmilag az SD-04-re megy.
- Ellenőrizendő: a #58 a `docs/plans/CFA4-SMPTE-GAP-001-REPO-OSSZEVETES-2026-12-06.md` fájlt is hozza, ez az R1.14a szerint szintén csak jóváhagyás után mehet a repóba.

## 2. Léteznek-e a tervek a `docs/plans/`-ben (a `main`-en)?

| Terv | Állapot |
| --- | --- |
| CineCert v2.3 (`CFA4-CINECERT-001-v2.3.md`) | **Megvan**, 515 sor. A projektmappa-példánytól csak szóhasználatban tér el (az „upstream” szó a márkanév helyett); tartalmilag egyezik. |
| WP00 gap matrix (`docs/audit/CINECERT-WP00-GAP-MATRIX-2026-11-13.md`) | **Megvan** |
| PROCODEC-002, DCPVAL-LIBDCP, DCPOMATIC | **Megvan** |
| SMPTE hiánypótlási terv (CFA4-SMPTE-GAP-001) | **Nincs a `main`-en** (csak a #58 ágon). |
| Repo-összevetés 2026-12-06 | **Nincs a `main`-en** (csak a #58 ágon). |
| CineCert átadás PROCODEC-002 | Nem találtam a `docs/plans/`-ben; a projektmappában van. |

## 3. CineCert, a CineCert-only részek (mit jelent a terv szerint)

| Elem | Hol | Állapot |
| --- | --- | --- |
| WP01-A oracle-telepítő (asdcplib, Photon, Clairmeta) | `xtask cinema-oracles`, `scripts/dev/setup-cinema-oracles.sh`, `crates/cinema-acceptance` | **Kész** (kód megvan; a futtatást itt nem ellenőriztem) |
| WP08 mxf-digest | `crates/cinema-pkg/src/mxf_digest.rs`, `tests/mxf_digest_corpus.rs` | **Kész** (a korpusz-teszt `CFA4_CINEMA_CORPUS` nélkül kimarad) |
| WP08 VTFP | `vtfp.rs`, `tests/vtfp_vectors.rs` (5 CPL a tárolóban) | **Kész** |
| WP09 ISDCF | `isdcf/`, `dcnc.rs`, `tests/dcnc.rs`, `isdcf_snapshot.rs` | **Kész** |
| WP13 átadás/archiválás | `archive.rs`, `delivery.rs`, `drive.rs` + tesztek | **Kész** |
| ch.8 átvételi teszt | `crates/cinema-acceptance` | **Részleges/ellenőrizendő**: egyetlen `lib.rs`; a terv ch.8 pontjaival még nem vetettem össze soronként |
| WP17 Auro-3D | `crates/auro` van | Kapuzott (valódi Auro minta + jogi ellenőrzés kell); nem vizsgáltam |

A többi WP (DCP/IMF export, J2K, felirat, validálás, KDM) más projekteké (PROCODEC-002, DCP-VALIDATION, G2), a 2026-11-15-i döntés szerint.

## 4. SMPTE hiánylista SD-01..SD-11 (kódkeresés alapján, `main`)

| Csomag | Mi kell | Állapot a `main`-en | Megjegyzés |
| --- | --- | --- | --- |
| SD-01 ST 429-2 kiadások | szabályonként kiadás-hivatkozás | **Részleges** | `dcp-validate` 29 szabály; a kiadás-hivatkozás nem következetes. **DCP-VALIDATION projekté** (István 2026-11-29) |
| SD-02 ST 429-17 XML | XML-megkötések ellenőrzése | **Hiányzik** | nincs „429-17” hivatkozás a kódban. DCP-VALIDATION projekté |
| SD-03 ST 429-20 MXF | MXF-megkötések | **Hiányzik** | nincs „429-20” hivatkozás. DCP-VALIDATION projekté |
| SD-04 3D DCP export | `MainStereoscopicPicture` írás | **Olvasás kész, írás hiányzik** a `main`-en | a `crates/dcp` CPL-ben olvasás van; írás csak a #59-ben |
| SD-05 zárt felirat sáv | `MainClosedCaption` írás | **Olvasás kész, írás hiányzik** | `AssetKind::MainClosedCaption` csak olvasás/import |
| SD-06 felirat 2014-es névtér | `Zposition`, `LoadVariableZ` | **Részleges** | a `captions/src/dcst.rs` a `LoadVariableZ`-t kihagyja (nincs 3D írás); az Interop felirat PROCODEC-002-é |
| SD-07 titkosított trackfájl | írás | **Hiányzik** | KDM kód van (`engine/kdm.rs`), írás nincs; G2/WP10 ütemezése, DCPOMATIC D4 szerint vár |
| SD-08 HFR 96/100/120 | export és validálás | **Hiányzik/ellenőrizetlen** | a `media.rs` ellenőrzi a képfrekvenciát, 96/100/120 export nincs bizonyítva |
| SD-09 VOLINDEX kapcsolható | beállítás | **Részleges** | a VOLINDEX mindig íródik (`dcp_out.rs:845`), kapcsoló nincs |
| SD-10 ST 428-24 DCDM | csomagolt kép | **Hiányzik** | licencellenőrzés előfeltétel |
| SD-11 ST 429-14 aux data | felismerés/ellenőrzés | **Részleges** | `AssetKind::AuxData` felismerve; ellenőrző szabály nincs |

## 5. Pótlási terv (javaslat)

Minden lépés külön PR, friss `main`-ből (R1.5), PR-onként „Gazda: …” issue, a sorrend István döntése szerint.

0. **Jóváhagyás után**: a SMPTE terv és ez a lista bekerül a `docs/plans/` alá. A #58 lezárása/átírása a #58 tulajdonosáé (R1.8), ezért ezt a tulajdonos döntse el. A #59-et nem nyúlom, amíg a terv nincs jóváhagyva.
1. **SD-04** (P2): a #59 áttekintése a jóváhagyott terv szerint; ha a tulajdonos kéri, tartalmilag átvétel új ágra.
2. **SD-06 3D-rész** (`Zposition`, `LoadVariableZ` írás a 2014-es névtérben), az Interop-rész PROCODEC-002-é.
3. **SD-05** (zárt felirat sáv írása, validálás).
4. **SD-09** kapcsoló (kis csomag), majd **SD-08**, **SD-11**; **SD-10** csak licencellenőrzés után.
5. **SD-01..03** és **SD-07** nem ez a projekt; csak jelzés a „Gazda” issue-ban.
6. CineCert: ch.8 átvételi teszt soronkénti összevetése (külön kis jelentés), WP17 kapuzva marad.

Szabványok csak a privát `CFA4-private` repóban, a publikus repóba nem kerülnek.

## 6. Kérdések Istvánnak

1. Jóváhagyod-e ezt a listát és a sorrendet?
2. A #58 (terv PR-ban) hogyan legyen kezelve: lezárás és tiszta PR a jóváhagyás után, vagy marad?
3. A #59 (SD-04) a jóváhagyás előtt készült: elfogadod tartalmilag, vagy a jóváhagyás után újrakezdjük?
4. Mivel 60 nyitott PR van (korlát 30): kifejezetten kéred az új PR-okat (R1.11)?

**Jóváhagyás (István, 2026-12-06):** a lista és a sorrend (1. kérdés) jóváhagyva, a dokumentum FINAL 1.0. A 2–4. kérdésre István még nem válaszolt; ezek addig nyitottak, és a #58, #59 sorsát nem érintjük.

**Döntés (István, 2026-12-06), 2. kérdés:** a #58 lezárandó, a jóváhagyott terv változatlanul, külön tiszta PR-ban kerül a `docs/plans/` alá. A #58 lezárását a PR tulajdonosa végzi (R1.8). A 3. és 4. kérdés nyitott.

## 7. Rögzített döntések (István, 2026-12-06)

- A hiánylista és a pótlási terv FINAL 1.0, jóváhagyva.
- A #58-at le kell zárni (a terv nem mehet PR-ban); a jóváhagyott terv külön, tiszta PR-ban kerül a `docs/plans/` alá, de csak István kifejezett kérésére a 30-as korlát felett. A #58 lezárását az SMPTE-szál végzi.
- A #59-et (SD-04) István tartalmilag elfogadta, bár a terv jóváhagyása előtt készült; a #59 az SMPTE-szál PR-ja, ezt a szál nem érinti.
- Új PR-ok a 30-as korlát felett: István kifejezetten kérte (2026-12-06).
- Az AI-tárolóra vonatkozó döntések: `CFA4_AI_modules_hianylista_2026-12-06.md` 6. szakasz.

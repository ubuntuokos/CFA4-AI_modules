# Hiánylista: CFA4-AI_modules és az AI-részek elhelyezése (2026-12-06)

Állapot: **FINAL 1.0, JÓVÁHAGYVA (István, 2026-12-06)**; PR nélkül (R1.14a), új PR csak István kifejezett kérésére. Kódot jóváhagyásig nem írok. Kiegészíti a `CFA4_hianylista_es_potlasi_terv_2026-12-06.md` fájlt (CFA4-editor).

## 1. Folyik-e a munka a CFA4-AI_modules tárolóban?

Igen, de a tároló lemaradt. A `main` utolsó commitja 2026-11-16, 42 commit. 15 nyitott PR van, jellemzően: #70 PLANS-1 (jóváhagyott AI-tervek a `docs/plans` alá), #68 SYNC-1 (a CFA4-editor `main` bevezetése), #66 G12-SYNC, #63 MM-F1 (`cfa4-ai-models` típusok és katalógus), #61 DEPS-1, #60 AI-UI (Qt 6 felület leírása), #59 ADR 0008 kiegészítés.
A tároló egy régebbi CFA4-szeletet tartalmaz (`crates/`: speech, tts, tts-text, engine, render… 50 crate körül); a `mi`, `objtrack`, `auro` crate-ek itt **nincsenek**.

## 2. Szabályfájlok és tervek

| Elem | Állapot |
| --- | --- |
| `VISION.md`, `AGENTS.md`, `CLAUDE.md` | megvan |
| `docs/coordination.md` | **hiányzik** (a CFA4-editorban megvan). A koordinációs szabályok (R1.x, gazda) itt nincsenek leírva. |
| `docs/plans/` | **hiányzik a `main`-en**. Csak a #70 PR hozza: ADR-0008 kiegészítés S1–S3 (tervezet), CFA4-AI-200-TERV-002, CFA4-AI-UTEMTERV-2026-11-27, CFA4-MODEL-MANAGER-001, PG-állapot és PG-C ütemezés, plusz 3 CSV. |
| `docs/adr/ADR-0008-ai-processing-layer.md` | megvan, állapota: elfogadva, „KÓD MÉG NINCS” |
| `docs/ai/` (200 típusú besorolás, modellválasztás, ACS, PostgreSQL) | megvan |
| `crates/ai-models` (MM-F1 modellregiszter) | csak a #63 PR-ban |

## 3. AI-részek elhelyezése: kész / részleges / hiányzik

István szabálya: az AI-alkalmazások helye a CFA4-AI_modules.

| Elem | Hol van most | Állapot / javaslat |
| --- | --- | --- |
| AI-tervek (matting, model-training, orchestration F2, greenscreen, lineart, lints, media-intelligence v2.0) | **CFA4-editor** `docs/plans/` (7 fájl) | A tervek ott megvannak, de az AI-tárolóban `docs/plans/` nincs (#70 még nyitott). Döntés kell: a terv másolata/áthelyezése az AI-tárolóba. |
| AI-200 terv, ütemterv, Model Manager, PG-ütemezés | CFA4-AI_modules, csak #70-ben | **Részleges** (PR-ban, a `main`-en nincs) |
| `crates/mi` (media intelligence) | **CFA4-editor** | **Rossz helyen?** AI-jellegű, javaslat: az AI-tárolóba. Döntés kell. |
| `crates/objtrack` (objektumkövetés) | **CFA4-editor** | Ugyanez. |
| `crates/speech`, `tts`, `tts-text` | mindkét tárolóban | **Kettős**: szinkron nincs garantálva; a #68 SYNC-1 ezt rendezheti |
| Modellregiszter (`ai-models`) | AI_modules #63 | **Részleges** (PR) |
| AI-feldolgozó réteg (ADR 0008, F0–F6) | AI_modules | **Terv kész, kód hiányzik** (az ADR maga írja) |
| Qt 6 AI-felület | AI_modules #60 | **Részleges** (csak leírás, PR) |
| **Auro-3D detektor / WP17** | **CFA4-editor** `crates/auro` (README, harletty-bridge-alapú, issue #299) | Nem AI-modell, hanem jelfeldolgozó/bitpontos audioeszköz (a CineCert-terv WP17-je). **Javaslat: marad a CFA4-editorban**, mert a DCP/audio útvonalhoz tartozik és nincs benne tanult modell. Ha István AI-nak tekinti, kell a döntése. A WP17 CineCert-oldali kapuja (valódi Auro-DCP minta, jogi ellenőrzés) változatlan. |
| Egyéb CineCert-részek | — | nincs AI-jellegű elem |

## 4. Pótlási terv (javaslat)

1. Jóváhagyás után: a #70 (AI-tervek) beolvasztása a gazda dolga; én csak jelzem. A hiányzó `docs/coordination.md` pótlása az AI-tárolóban (a CFA4-editor példány alapján, külön jóváhagyott lépésként).
2. A CFA4-editor AI-tervei (7 fájl) és az AI_modules `docs/plans` tartalmának egyeztetése: melyik példány az érvényes.
3. A `mi` és `objtrack` áthelyezése/szinkronja: csak István döntése után, mert a #68 SYNC-1 és a `crates/*` glob miatt ütközhet más projektekkel (R1.4).
4. A `speech`/`tts` kettősség rendezése a #68 után.
5. Az Auro-3D marad a CFA4-editorban, hacsak István mást nem dönt.

## 5. Kérdések Istvánnak

1. Az Auro-3D (`crates/auro`, WP17) maradjon a CFA4-editorban (javaslat), vagy menjen az AI-tárolóba?
2. A `mi` és `objtrack` crate-ek költözzenek az AI-tárolóba?
3. A 7 AI-terv a CFA4-editor `docs/plans`-ben maradjon, vagy csak az AI-tárolóban legyen?
4. Az AI-tárolóban 15 nyitott PR van: az új munka előtt kéred a #68 SYNC-1 és #70 beolvasztását?

## 6. Rögzített döntések (István, 2026-12-06)

1. Az 5. szakasz javaslatai elfogadva.
2. Az Auro-3D (`crates/auro`, WP17) nem AI-vezérelt (determinisztikus jelfeldolgozás), ezért a CFA4-editorban marad.
3. Az `objtrack` az AI-tárolóba költözik. A `mi` egyelőre marad a CFA4-editorban, mert a `cfa4-store` függ tőle (kártya: „Csak az objtrack költözik most”).
4. A 7 AI-terv a CFA4-editor `docs/plans/`-ben marad, és másolat kerül az AI-tároló `docs/plans/`-ébe is.
5. A CFA4-AI_modules saját beolvasztási gazdát kap; beolvasztásai nem kerülnek a CFA4-editor „Gazda: …” issue-jaiba. A tároló beállítása folyamatban van.
6. Az új munka előtt a #68 SYNC-1 és a #70 PLANS-1 beolvasztása kérve (gazda-issue: #69, #71).
7. Új PR csak István kifejezett kérésére nyílik a 30-as korlát felett; az `objtrack` törlése a CFA4-editorból a #72 beolvadása után, külön kéréssel.

## 7. Végrehajtási állapot

- Kész: AI_modules PR #72 (draft): `objtrack` + a 7 terv másolata; gazda-issue #73. A `Rust dependencies (cargo-deny)`, a `cfa4-gate` és a `PostgreSQL 18 store (PG-1)` ellenőrzés piros; a cargo-deny és a gate a `main`-en is piros (javítás: #61), a PG-1 hibáját még nem vizsgáltam végig (a tesztek zöldek, a lépés kilépési kódja 1).
- Hátra: lásd `CFA4_AI_modules_potlasi_terv_2026-12-06.md` (L2–L10).

8. Az AI-részek elhelyezéséről szóló 3. szakasz javaslatai elfogadva (István, 2026-12-06), ugyanígy a pótlási terv javaslatai (`CFA4_AI_modules_potlasi_terv_2026-12-06.md`).

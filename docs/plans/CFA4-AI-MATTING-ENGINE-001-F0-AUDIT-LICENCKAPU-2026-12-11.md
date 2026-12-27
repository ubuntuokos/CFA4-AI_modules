# AI-matte motor F0: audit, gap-lista és licenckapu (D1) – jóváhagyásra

**Dátum:** 2026-12-11 · **Állapot:** VÉGLEGES, JÓVÁHAGYVA (István, 2026-12-11 19:41Z; a 3. pont javaslatai is: RVM és BMV2 súly- és tanítóadat-licenc ellenőrzése, blokk esetén saját kódú időbeli matte) · **Terv:** `CFA4-TELJES-HATRALEVO-TERV-2026-12-11.md` D1 sor; `CFA4-AI-MATTING-ENGINE-001-1.0` §19, §21 F0.
**Módszer:** csak a repók és a tervek olvasása; külső forrást (BMV2/RVM tárolók, súlyfájlok licence) **nem** néztem meg, ezért a licencek a tervben szereplő állítások, nem ellenőrzött tények.

## 1. Gap-lista (mi van, mi hiányzik)
| Elem | Állapot | Hiány |
|---|---|---|
| Kulcsolók (Ultra, Color, Luma, Track Matte, Spill, Difference, Inner/Outer, Translucent, matte-tisztítás) | `main`-en, editor | AI-matte nem használja; közös matte-szerződés nincs (C1/C2) |
| Modellkezelő típusok (`cfa4-ai-models`), `ai-runtime-api` | AI_modules `main` | PG-táblák, tárhely, modelscan, letöltés, licenc-elfogadás (E1, E2) |
| Worker-protokoll és manifest | SDK (3. protokollverzió, 6. manifest) | matte-sík, rekurrens állapot, seek/cancel üzenetek (F1) |
| BMV2, RVM backend, adapter | **nincs kód** | teljes D2–D4 |
| Qt6 AI Matting munkaterület | nincs | D5; panel-leírás: `docs/ai/qt6-ai-felulet.md` |
| Mérőkészlet | szintetikus Z0 | haj/átlátszó/motion blur/egyenetlen fény (B3) |

## 2. Licenckapu-javaslat (a terv §19 formális döntési értékei)
| Backend | Javasolt állapot | Indok és feltétel |
|---|---|---|
| BMV2 | **LICENSE_REVIEW_REQUIRED** | a terv szerint MIT, de a **súlyfájl és a tanítóadat licence ellenőrizetlen**; a ellenőrzés nélkül nem töltjük be. Ha nincs nyílt súlylicenc: saját kódú alternatíva (referencia-háttéres matte klasszikus módszerrel), nem külső anyag. |
| RVM | **LICENSE_REVIEW_REQUIRED**, a megvalósítás **blokkolt** a döntésig | a terv szerint GPL-3.0; a CFA4 GPL-3.0-or-later, tehát a kódlicenc elvben összefér, de a súlyok és a tanítóadatok (VideoMatte240K stb., `modellvalasztas-091.md`: „részben ismeretlen”) licence nem tisztázott; a külön folyamat **nem** szünteti meg a GPL-kötelmeket (terv §19). |
| MODNet | csak jelölt, nem jóváhagyott (2026-11-23) | változatlan |
**Szabály (István):** ahol nincs licenc, ott saját kód és procedurális anyag; RVM-et nem helyettesítünk csendben más modellel.

## 3. Döntés kell tőled (T3)
1. RVM: továbbmenjünk-e a súly- és tanítóadat-licenc ellenőrzésével, és ha **LICENSE_BLOCKED**, a D4 helyett saját kódú időbeli matte (a kulcsoló + guided filter + optikai-folyam alapokon) legyen-e a terv? (javaslom: igen, ellenőrzés, blokk esetén saját kód)
2. BMV2: a súly-licenc ellenőrzése jóváhagyva-e, ugyanezzel az elvvel? (javaslom: igen)
Amíg nem döntesz: a D2 (egységes interfész, matte-pipeline) és az E-sorok futnak, a D3/D4 áll.

## 4. A licenc-ellenőrzés eredménye (2026-12-11, a jóváhagyott 3. pont szerint)
Forrás: a két projekt GitHub-főoldala (olvasva 2026-12-11); a súlyfájlokat, a Google Drive/Baidu tárolót és a tanítóadat-oldalakat **nem** nyitottam meg.
| Backend | Kód | Súlyok | Tanítóadat | Ítélet |
|---|---|---|---|---|
| BMV2 (BackgroundMattingV2) | MIT (a főoldal: „updated … to MIT License”) | a főoldalon **nincs licenc-állítás** | VideoMatte240K, PhotoMatte85: a főoldalon **nincs feltétel** | kód: jóváhagyva; súly: **LICENSE_BLOCKED, amíg írott licenc nincs** |
| RVM (RobustVideoMatting) | GPL-3.0 (a főoldal: „re-released under GPL-3.0”), összefér a CFA4 GPL-3.0-or-later licencével | **nincs licenc-állítás** (Google Drive/Baidu) | **nincs állítás** | kód: LICENSE_APPROVED_WITH_CONDITIONS (GPL-kötelmek, a külön folyamat ezt nem szünteti meg); súly: **LICENSE_BLOCKED, amíg írott licenc nincs** |
**Következmény (István szabálya: licenc nélküli dolgot saját kóddal oldunk meg):** a súlyokat nem csomagoljuk és nem töltjük le automatikusan. D3/D4 első, szállítható útja a **saját kódú matte** (referencia-háttéres és időbeli, klasszikus módszerekkel, saját procedurális tesztanyagon mérve); a BMV2/RVM-adapter csak akkor készül, ha írott súlylicenc előkerül (T4: ha van tudomásod róla, jelezd). A D2 (egységes interfész, pipeline) változatlanul halad, a backend-regiszter mindkét utat hordozza.

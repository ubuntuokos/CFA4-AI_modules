# CFA4-LOSSLESS-MEDIA-TOOLS-001 – a következő fázis terve

**Állapot:** TERVEZET, jóváhagyásra vár (István). Ez a dokumentum csak MD fájl, nem kerül PR-be. Kód nem készült, PR nem nyílt.
**Dátum:** 2026-11-25
**Alap:** az 1.1-es terv (`media-cutter-f0/…-1.1.md`), az F0-jelentés, a #1124 és a #1198 PR tartalma, valamint a `main` jelenlegi állása (`ba83d2fa`).

---

## 1. Hol tartunk (ellenőrzött állapot)

| Mi | Állapot | Honnan tudom |
|---|---|---|
| Terv 1.1 + F0-jelentés | **Nincs a `main`-en**, a #1124-ben van | `docs/plans/` a `main`-en nem tartalmazza |
| F1 (K1–K3), F2 (K4–K5), F3 (K6, K7, K14), F4 | **Kész, de nincs beolvasztva**: #1124 még nyitva (8311 sor, 75 fájl, 26 commit) | PR-adatok; `segments.*` és `markers.importCsv` a `main`-en nem található |
| K13 (teljes streamlista, ffprobe-egyezés) | **Beolvasztva** (#1198, 2026-11-15) | PR-adatok, a commitok a `main`-en vannak |
| A #1124 beolvaszthatósága | **Ütközik a `main`-nel.** A PR alapja 1112 committal régebbi. Ütköző fájlok: `crates/engine/src/lib.rs`, `docs/audit/README.md`, `i18n/hu.tsv` | próbamerge (`git merge-tree`), semmi nem íródott |
| K8–K12, K15, K16 | A SCE-001 / R1 területe, ebben a tervben csak követelmény | terv 3.2, 3.4 |
| Teljesítménymérés a referenciagépen | Nyitott | F4-jelentés 5. pont |
| Jogi licencellenőrzés | Nyitott, tulajdonosi feladat | terv 8., F4-jelentés 6. pont |

A „hiányzó vágóképességek felmérése” (a #1124 két dokumentuma) ezért ma még csak a PR-ben él: a `main` felhasználója a K13-on kívül semmit nem kapott ebből a projektből.

A K8–K16 sorokból ezt találtam a `main`-en (felületesen néztem, nem mérés): a `crates/export/src/audio_copy.rs` fejléce szerint az MP3, Opus, AC-3 és ALAC másolása még hiányzik (K15); a `cfa4_codecs::mkv` létezik, de Matroska-forrás Smart Cutja nem látszik (K9); VA-API HEVC/AV1 kódolóra (`hevc_vaapi`, `av1_vaapi`) a `crates/` alatt nem találtam utalást (K12); a megszakítás körül folyik munka másik projektben (C0, #1800, #1803). Ezeket a fázis elején érdemes újra ellenőrizni.

---

## 2. A logikus következő lépés

A tervben minden fejlesztési fázis (F1–F4) kész. A legnagyobb kockázat most **nem hiányzó funkció, hanem az, hogy a kész munka elavul**: minden nap, amíg a #1124 nincs a `main`-en, nő az ütközés, és a felhasználó nem kap semmit. Ezért a javasolt sorrend:

### F5-A: a #1124 beolvaszthatóvá tétele (első, blokkoló lépés)

- A saját ágamba (`claude/project-thread-pzk4nu`) beolvasztom a `main`-t (merge, **nem** rebase és nem force-push, hogy a CodeRabbit-előzmények és a hivatkozások megmaradjanak).
- Az ütközések feloldása: három fájl, egyik sem logikai ütközés a próbamerge alapján (parancsregisztráció a `lib.rs`-ben, egy audit-index, egy fordítási katalógus), de a `lib.rs` miatt a teljes `cfa4-engine` tesztet újra kell futtatni.
- Minőségkapuk újra (`cargo xtask ci`, engine-tesztek, ruff, pytest). A teljes workspace-teszt helyben >1 óra, ezt a `cfa4-full-validation` CI futtatja.
- **Beolvasztást nem én végzek.** A merge a gazda dolga; én csak zöld, ütközésmentes fejet adok át, és a #1314-es átadási issue-t frissítem.
- Kilépési feltétel: a PR „mergeable”, a kapuk zöldek, a gazda megkapta az átadást.

Ez kb. egy rövid, jól körülhatárolt munka, és minden további lépés ettől függ (a K8, K15 stb. ugyanazokat a parancsfájlokat érinti).

### F5-B: a #1124 beolvasztása után – ellenőrzés a `main`-en (kis lépés)

- A szegmens-, jelölő- és képkocka-képességek füstpróbája a Qt GUI-ban, valódi motorral (`cfa4-qt --smoke --screenshot`), képernyőképpel.
- Az 1.1-es terv és az F0-jelentés bekerül a `main`-re a #1124-gyel (VISION 2.6), állapotjelzés frissítésével: F1–F4 kész.

### F5-C: a hiányzó képességek zárása (a SCE-001-gyel egyeztetve – lásd D9)

Ha István és a gazda úgy dönt, hogy ez a projekt átveszi a SCE-001 azon sorait, amelyek önállóak és kis kockázatúak, a javasolt sorrend (érték/kockázat szerint):

| Sorrend | Pont | Miért ebben a sorrendben | Kockázat |
|---|---|---|---|
| 1 | **K15** hangmásolás: MP3, Opus, AC-3, E-AC-3, ALAC, FLAC | Önálló (`audio_copy.rs`), tiszta Rust, ffmpeg-orákulummal mérhető; ma ezek a hangsávok **eldobódnak** a vágott kimenetből, ez a legérzékelhetőbb hiány | Közepes: kodekenkénti keretezés és pre-roll (Opus pre-skip, MP3 bit-reservoir) – a szinkront mérni kell |
| 2 | **K16** hiányzó WP-09 tesztek (eltérő timescale, VFR, HDR, megszakítás) | Olcsó, és a K15/K9 előtt kell, hogy legyen védőháló | Alacsony |
| 3 | **K8** Smart Cut megszakítása és műveleti napló | Függ a C0 munkától (#1800, #1803 nyitott), ezért csak azok beolvasztása után, hogy ne legyen kettős munka | Közepes (átfedés a C0-val) |
| 4 | **K9** Matroska/WebM forrás Smart Cutja | Nagy, de a tervben leírt minta (MP4-út tükrözése) adott; MKV-forrás nélkül a „teljes” kritérium (3.4) nem teljesül | Magas: új demux→GOP-index→csomagmásolás út, sok kombináció |
| 5 | **K12** HEVC/AV1 határ-újrakódolás gyártófüggetlenül | Tulajdonosi döntés megvan (2026-11-13), de az SVT-AV1-hez licencellenőrzés kell, és a VA-API kódolók a `cfa4-route`-on át csak valódi AMD/Intel GPU-n mérhetők | Magas: hardverfüggő mérés, licenc |
| – | **K10, K11** streamválasztás, remux, forgatás/metaadat | Nagy és a SCE-001 P2/P2a/P3-mal közös végrehajtó; nem érdemes kettéosztani | Magas, **a SCE-001-ben marad**, kivéve ha külön döntés mást mond |

Minden pont külön jóváhagyással indul (terv 14.), ahogy eddig is.

### F5-D: lezárás

- Teljesítménymérés a referenciagépen az F4-jelentés eljárása szerint. A szabály szerint gépadatot nem kérek István-tól; a mérést a referenciagépen futtatható formában készítem elő, az eredményt a jelentéshez kell fűzni.
- Jogi licencellenőrzés: tulajdonosi feladat, nem fejlesztői.
- Az 1.1-es terv 11. pontjának (elfogadási kritériumok) záró ellenőrzése, projektlezáró jelentés.

---

## 3. Kockázatok

1. **Elavuló PR (a legfontosabb).** 1112 commit lemaradás, és a `lib.rs` közös hely, amit sok más projekt módosít. Minél tovább vár, annál többször kell újra ütközést oldani. Ellenszer: F5-A azonnal, és a gazdával az átadás időpontjának egyeztetése.
2. **Összeolvasztáskor elromló viselkedés.** A `main` azóta változott (pl. FFmpeg 9.1-es váltás #1826, a Qt GUI valódi motoros tesztjeinek önálló jobja #1828). A K1 és a K14 az exportúton, a K7 a képkocka-exporton dolgozik; ezekre külön újra kell futtatni az orákulumos teszteket az újabb FFmpeg-gel is.
3. **Projektek közti átfedés.** A K8/K15/K16 átvétele ütközhet a SCE-001 és a C0 ütemezésével (CLAUDE.md 3.: másik projekt feladatát nem vehetem át). Döntés nélkül ezeket nem kezdem el.
4. **Hardverfüggő pontok (K12).** AMD/Intel VA-API kódolás csak a referenciagépen mérhető; az SVT-AV1 licenc- és csomagolási kérdéseket vet fel (restricted extras).
5. **Hangszinkron a K15-nél.** A veszteségmentes hangmásolásnál a keretek és az edit lista pontatlansága hallható szinkronhibát ad; ezért csak orákulumos méréssel (`verify_audio_copy`) fogadható el.
6. **Helyi tesztfutás korlátja.** A teljes workspace-teszt a konténerben nem fér bele az időkorlátba; a teljes validáció a CI-n és a gazdánál fut. Két ismert, a `main`-en is meglévő hiba (`adpcm_oracle ima_wav.wav`, `workflows phone_vfr_clip…`) nem ennek a projektnek a hibája.

---

## 4. Nyitott döntések (javaslattal)

| # | Kérdés | Javaslat |
|---|---|---|
| D8 | Ki oldja fel a #1124 ütközéseit? | **Ez a szál** (a saját ágát), merge-del, force-push nélkül; a beolvasztás a gazdánál marad |
| D9 | Átveszi-e ez a projekt a SCE-001-ből a K15-öt és a K16-ot (és a C0 után a K8-at)? István és a gazda együtt döntsön (CLAUDE.md 3., `docs/coordination.md` §2.8) | **Igen K15 és K16**, mert önállóak és ma ténylegesen veszítenek adatot (eldobott hangsávok); a K8 a C0 beolvasztása után |
| D10 | A K9 (MKV Smart Cut) ebben a projektben készüljön-e, vagy marad a SCE-001-ben? | Maradjon a SCE-001 ütemezésében, de ha István gyorsabban akarja, a K15/K16 után kerüljön ide |
| D11 | A K12-höz: mehet-e az SVT-AV1 licenccel és csomagolással együtt, és melyik gép méri a VA-API-t? | Először a licencellenőrzés (nem fejlesztés); a mérés a referenciagépen, a `docs/development/reference-machine.md` szabályai szerint |
| D12 | Kell-e FFmpeg-háttér a remuxhoz/MKV-hoz (korábbi D3)? | **Nem**; a natív út marad. Csak külön, a SCE-001 hatókörét bővítő döntéssel |
| D13 | Mikor és ki végzi a jogi licencellenőrzést (terv 8.)? | Tulajdonosi feladat; az F5-D előtt nem blokkol, de a projekt „kész” állapotához kell |

---

## 5. Javaslat összefoglalva

1. **Most:** F5-A (a #1124 ütközéseinek feloldása, kapuk zölden, átadás a gazdának). Jóváhagyás: D8.
2. **A beolvasztás után:** F5-B (füstpróba a `main`-en, állapotjelzés).
3. **Döntés után:** F5-C a K15 → K16 → (K8) sorrendben, külön jóváhagyással pontonként. Jóváhagyás: D9.
4. **Végül:** F5-D (teljesítménymérés, licenc, záró jelentés).

Ha a fentiből csak egyet hagysz jóvá, az legyen az **F5-A**: ez nem fejleszt új funkciót, csak azt teszi elérhetővé, ami már elkészült.

---

*Megjegyzés: a `main`-re vonatkozó K8–K12/K15 megállapítások gyors kereséssel készültek (grep, fájllista), nem tesztfuttatással; a fázis indításakor újra ellenőrzöm.*

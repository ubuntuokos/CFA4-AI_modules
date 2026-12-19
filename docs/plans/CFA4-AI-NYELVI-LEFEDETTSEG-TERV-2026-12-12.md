# CFA4-AI-NYELVI-LEFEDETTSEG – az AI-tervek nyelvfüggő moduljai a CFA4 összes támogatott nyelvére (1.2 VÉGLEGES)

> **Állapot:** JÓVÁHAGYVA, VÉGLEGES 1.2 (István, 2026-12-19: „jóváhagyom véglegesítsd és mehet”; benne a 8. fejezet, NY-2b). Az 1.1-et István 2026-12-12-én hagyta jóvá.
> **Dátum:** 2026-12-12 · **Kérte:** István („csak az AI-tervek nyelvi moduljaira gondoltam”).
> **Hatókör:** csak az AI-modulok nyelvfüggő képességei (felismerés, igazítás, fordítás, TTS, szöveg-előfeldolgozás). **Az UI-sztringek (i18n/*.tsv) fordítása NEM része**; ha azt is kéred, az külön kérdés és külön terv.
> **Szabályok, amiket követ:** a modelleket a CFA4 nem terjeszti, a felhasználó tölti le az első használatkor és ő ismeri meg a feltételeket; a modell/súly licence nem akadály, csak a megjelenített figyelmeztetés + egyszeri elfogadás (R0.2, memória: István 2026-11-07). A kód- és függőséglicencek a GPL-szabályok szerint maradnak (R3.x). Nincs saját modell.

## 1. A támogatott nyelvek listája (forrás)

Forrás: `ubuntuokos/CFA4-editor`, `python/cfa4_qt/i18n.py` `LANGUAGES` szótár + az `i18n/*.tsv` fájlok (ugyanaz a 35 kód mindkét helyen), és `docs/localization-parity.md`. Emlékezetből nem vettem.

35 nyelvkód: `en, en-gb, en-au, hu, de, es, fr, it, pt-br, id, ja, ko, zh-cn, ru, uk, pl, tr, nl, cs, vi, zh-hant, el, sv, sr-latn, bg, ka, da, fi, lt, hr, kk, sl, et, sr, te`.
Ez nyelvészetileg 32 nyelv (az angol 3 változat; a szerb 2 írásrendszer; a kínai 2 írásrendszer). A `te` (telugu) csak a Qt6 GUI-ban van (az egui nem tudja alakítani) – az AI-felület Qt6-only, ezért ez nem korlát.
**Megjegyzés:** a `localization-parity.md` Hindi/Arab sorai „none” állapotúak, és nincsenek a `LANGUAGES`-ben, ezért nem tekintem őket támogatottnak. Ha mégis annak számítanak, szólj (ez a lista egyetlen értelmezési pontja).

## 2. Nyelvfüggő AI-modulok (a repók szerint)

| Modul | Hol van most | Nyelvi állapot a kódban |
|---|---|---|
| Beszédfelismerés (Whisper, candle) | `crates/speech` | többnyelvű modellek a katalógusban; nyelvválasztás van |
| Szavankénti időzítés / felirat-igazítás | `crates/speech` (Whisper DTW); F3: wav2vec2 | **F3 terv: csak angol** (ADR/`modellvalasztas-091.md` 3.3) |
| VAD (Silero), diarizáció, beszélőazonosítás | `crates/speech`, `speech-worker` | nyelvfüggetlen |
| Nyelvfelismerés | Whisper | beépített |
| Szövegfordítás | terv: MADLAD-400 (ADR-0008), HTE (editor-terv) | nincs kód; a manifest `languages` mezője rögzíti (OPENSET-LLM-002 §) |
| TTS neurális | `crates/tts` (Kokoro) | `LANGUAGES = [("en-US", …)]` – **csak angol** |
| TTS szövegelőfeldolgozás | `crates/tts-text` | **csak `Lang::EnUs` / `EnGb`** (számok, pénz, dátum, rövidítés) |
| 200-típusos lista hangos képességei (hang-besorolas 35–46, 10–16, 38, 60) | terv | nyelvfüggők: ASR, fordítás, TTS, hangszerkesztés |

## 3. Nyelv × modul lefedettségi tábla

Jelölés: ✓ van modell a nyelvre · ◐ részleges/kerülőúttal · ✗ nincs · ? mérendő minőség. Az „✓” a modell nyelvlistájára vonatkozik, **nem a minőségre**; a minőséget mérni kell (§5).
Ellenőrzött források (2026-12-12, élő): Whisper `tokenizer.py` (100 nyelvkód, mind a 32 nyelv benne van, a kínai `zh`, a kantoni `yue` külön); MADLAD-400 3B-MT `spiece.model` (mind a 32 nyelv `<2xx>` tokenje megvan; Apache-2.0); Kokoro-82M v1.0 `VOICES.md` (9 nyelv); Piper `voices.json` (64 nyelvi kód; a lista alább abból).

| Kód | Nyelv | ASR + nyelvfelismerés (Whisper) | Szóidőzítés (Whisper DTW) | Forced alignment, nem angol | Fordítás (MADLAD) | TTS-hang | TTS-szövegelőfeldolgozás (most) |
|---|---|---|---|---|---|---|---|
| en | angol (US) | ✓ | ✓ | ✓ (F3 wav2vec2) | ✓ | ✓ Kokoro (20 hang), Piper | ✓ kész |
| en-gb | angol (UK) | ✓ | ✓ | ✓ | ✓ | ✓ Kokoro (8), Piper | ✓ kész |
| en-au | angol (AU) | ✓ | ✓ | ✓ | ✓ | ◐ nincs AU hang; en-GB hang | ◐ en-GB szabály |
| hu | magyar | ✓ ? | ✓ ? | MMS-FA | ✓ | ✓ Piper hu_HU (1 hang) | ✗ |
| de | német | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| es | spanyol | ✓ | ✓ | MMS-FA | ✓ | ✓ Kokoro (3), Piper | ✗ |
| fr | francia | ✓ | ✓ | MMS-FA | ✓ | ✓ Kokoro (1), Piper | ✗ |
| it | olasz | ✓ | ✓ | MMS-FA | ✓ | ✓ Kokoro (2), Piper | ✗ |
| pt-br | portugál (BR) | ✓ | ✓ | MMS-FA | ✓ | ✓ Kokoro (3), Piper | ✗ |
| id | indonéz | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| ja | japán | ✓ | ✓ ? | MMS-FA (romanizálás) | ✓ | ✓ Kokoro (5), Piper | ✗ |
| ko | koreai | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| zh-cn | kínai (egyszerűsített) | ✓ | ✓ ? | MMS-FA | ✓ | ✓ Kokoro (8, mind D-fokozat), Piper | ✗ |
| zh-hant | kínai (hagyományos) | ✓ (`zh`) | ✓ ? | MMS-FA | ◐ MADLAD `zh`; írásrendszer-átalakítás kell | ◐ csak zh_CN hang + szöveg-átalakítás | ✗ |
| ru | orosz | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| uk | ukrán | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| pl | lengyel | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| tr | török | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| nl | holland | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper (NL, BE) | ✗ |
| cs | cseh | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| vi | vietnami | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| el | görög | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| sv | svéd | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| sr | szerb (cirill) | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper sr_RS | ✗ |
| sr-latn | szerb (latin) | ◐ Whisper `sr`; cirill→latin átírás kell | ◐ | MMS-FA | ◐ MADLAD `sr`; átírás | ◐ sr_RS + átírás | ✗ |
| bg | bolgár | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| ka | grúz | ✓ ? (kis erőforrású) | ✓ ? | MMS-FA | ✓ | ✓ Piper | ✗ |
| da | dán | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| fi | finn | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| lt | litván | ✓ ? | ✓ ? | MMS-FA | ✓ | ✓ Piper | ✗ |
| hr | horvát | ✓ | ✓ | MMS-FA | ✓ | **✗ nincs Kokoro- és Piper-hang** | ✗ |
| kk | kazah | ✓ ? | ✓ ? | MMS-FA | ✓ | ✓ Piper (high, x_low) | ✗ |
| sl | szlovén | ✓ | ✓ | MMS-FA | ✓ | ✓ Piper | ✗ |
| et | észt | ✓ ? | ✓ ? | MMS-FA | ✓ | ✓ Piper | ✗ |
| te | telugu | ✓ ? | ✓ ? | MMS-FA | ✓ | ✓ Piper te_IN | ✗ |

Nyelvfüggetlen, minden nyelvre érvényes: VAD (Silero), diarizáció, beszélőazonosítás/-ellenőrzés, hangtisztítás/szétválasztás, zenei elemzés. Ezekhez nem kell nyelvi munka.

### Összegzés
- **ASR, nyelvfelismerés, szóidőzítés:** 35/35 lefedett (a szerb-latin átírással). Gyenge pont: a kis erőforrású nyelvek minősége (ka, kk, te, et, lt, hu?) – **mérés nélkül nem állítom, hogy jó**.
- **Fordítás:** 35/35 nyelvi irány megvan a MADLAD-400-ban (ellenőrizve a tokenlistán); `zh-hant` és `sr-latn` írásrendszer-átalakítást kér (szabályalapú, nem modell).
- **TTS-hang:** 31/35 teljes, 3 részleges (en-au, zh-hant, sr-latn), **1 hiányzik (hr)**. Több nyelvnél csak 1 hang van (hu), és a Kokoro kínai hangjai mind D-fokozatúak.
- **TTS-szövegelőfeldolgozás:** **csak angol van meg; mind a többi 31 nyelven hiányzik.** Ez a legnagyobb valódi munka, nem a modellkérdés.
- **Nem angol forced alignment:** az F3 csak angol; a többi nyelvhez külön modell kell (MMS-FA), vagy elég a Whisper-DTW szóidő (§4.3).

## 4. Hiányok és a lezárásuk (donor / modell)

Minden jelölt modellt a felhasználó tölt le; a licenc itt csak figyelmeztetés. A kódlicenc (GPL-kompatibilitás) a kapu.

1. **TTS-hang horvátra (hr).** *Helyesbítve 1.1-ben (NY-0):* MMS-TTS horvátra **nincs** (7. fejezet). Jelöltek: SpeechT5-hr finomhangolás, tartalékként Coqui VITS hr; licenc és minőség a NY-4-ben. Addig a `hr` „nincs hang”, kártyával jelezve, csendes szerb hang nincs (D3′).
2. **TTS-szövegelőfeldolgozás 31 nyelvre.** Nem modell, hanem szabály + nyelvenként tesztkorpusz (számok, sorszámok, dátum, pénz, mértékegység, rövidítés, G2P). A Piper és a Kokoro G2P-je espeak-ng-re / misakira épül; **az espeak-ng (GPL-3-or-later) és a misaki licencét, valamint hogy Rust-oldali (R5.4) vagy külön folyamatban futó komponens lesz-e, a P0-ban ellenőrizni kell** – ezt itt nem állítom. A magyar HTE-terv már számít a `cfa4-tts-text` magyar szabályaira, de a crate ma csak angolt tud.
3. **Nem angol szóidőzítés.** Első lépés: Whisper-DTW (már a kódban, 99 nyelv). Ha pontosabb kell: MMS forced aligner (torchaudio `MMS_FA`, ~1130 nyelv; a HF-átalakítás `MahmoudAshraf/mms-300m-1130-forced-aligner` lapja CC-BY-NC-4.0, nyelvszámot 158-nak jelöli – a két szám eltér, **a P0-ban eldől, melyik fedi a 35 nyelvet**).
4. **zh-hant, sr-latn, en-au.** Szabályalapú átalakítók (egyszerűsített→hagyományos kínai: OpenCC jellegű, szerb cirill→latin: 1:1 táblázat); en-au: en-GB hang, külön AU hang nincs. Az OpenCC licencét a P0-ban ellenőrizni kell.
5. **Hangválaszték.** Sok nyelven 1 Piper-hang van (pl. hu_HU). Több hang csak donor-kereséssel (a 200-as terv D13 elve), felhasználói letöltéssel; kérés esetén külön kör.
6. **Piper-licenc.** A hanglista `voices.json`-ban „mit” szerepel, de a hangok adatkészletenként eltérő licencűek lehetnek, és a Piper motor fejlesztése átkerült egy GPL-es ágra: ezt **hangonként és a motor oldalán a P0-ban ellenőrizni kell** (nem ellenőriztem).

## 5. Fázisok (jóváhagyás után; az editor-oldali kód nem az én hatókörömben van)

Hatókör-szabály: AI-s munka a `CFA4-AI_modules`, SDK az SDK, minden más az editor. Sorban állás: ugyanazt a fájlt érintő nyitott PR (jelenleg #190) után indulok.

| Fázis | Tartalom | Átvételi feltétel |
|---|---|---|
| NY-0 | Ellenőrzés élő forrásból: a hr MMS-TTS létezése, az MMS-FA nyelvlista, espeak-ng/misaki/OpenCC/Piper licenc, a manifest `languages` mező szerkezete | jelentés .md-ben, jóváhagyásra |
| NY-1 | Nyelvi lefedettség **adatként**: `languages` a manifestekben (ASR, MT, TTS, align) + **hiányzó-nyelv teszt**: minden támogatott nyelvkódra minden modulnál vagy van bejegyzés, vagy kifejezett „nincs” indokkal (a CI elbukik, ha új nyelv kerül a listába lefedetlenül) | zöld teszt, a tábla gépi másolata a repóban |
| NY-2 | TTS-szövegelőfeldolgozás: egy referencianyelv-csomag (magyar), a keret nyelvenként bővíthető (`Lang` kibővítése), nyelvenként golden-tesztek | magyar kész, a többi nyelv sorban |
| NY-3 | TTS-nyelvlista (`LANGUAGES`) a katalógusból, nem kódba égetve; kártya a hiányzó nyelvről (nincs csendes visszalépés) | Qt6 AI-felület mutatja |
| NY-4 | Minőségmérés a referenciagépen (cgroup, RTX 3060 csak): WER/CER mintán minden nyelvre, TTS-érthetőség, MT-minta. Eredmény a táblába | a „?” jelzések megszűnnek |
| NY-5 | Hiánypótlás (hr hang, MMS-FA, további hangok) a NY-0/NY-4 alapján | külön jóváhagyás |

Becslés nincs megadva: nincs mérésem; NY-2 a meghatározó (31 nyelv).

## 6. Döntések (eldöntve, István 2026-12-12: mind a javaslat szerint)

| # | Kérdés | Javaslat |
|---|---|---|
| D1 | A „támogatott nyelv” a 35 `LANGUAGES`-kód (Hindi/Arab nélkül)? | Igen |
| D2 | A TTS-szövegelőfeldolgozás nyelvenként, sorban készüljön (magyar elsőnek), vagy minden nyelv egyszerre? | Sorban, a magyarral kezdve |
| D3′ (D3 helyett, NY-0 után) | A horvát hang jelöltje SpeechT5-hr / tartalékként Coqui VITS hr (licenc-ellenőrzés után); addig „nincs hang” kártya, nincs csendes szerb hang? | Igen |
| D4 | Nem angol igazításra elég a Whisper-DTW, MMS-FA csak ha a mérés kéri? | Igen |
| D5 | Az UI-sztringek fordítása külön kör? (Nem kezdtem el.) | Külön kérdés |
| D6 (új) | Magyarhoz második hangnak az MMS `hun` (NC súly, felhasználói letöltés) felvehető a NY-3 katalógusba? | Igen |

## 7. NY-0 eredmények (2026-12-12, élő forrásból)

| Tétel | Eredmény |
|---|---|
| Horvát MMS-TTS | **Nincs**: a Meta MMS-lefedettségi táblában a `hrv` TTS oszlopa üres (ASR, LID van); `facebook/mms-tts-hrv` nem érhető el, a `mms-tts-hun` igen |
| MMS-TTS van | `hun`, `kaz`, `tel`, `bul`, `ell`; nincs: `est`, `kat`, `lit`, `slv`, `srp` (ezekre Piper-hang van) |
| Horvát jelöltek | `nikolab/speecht5_tts_hr` (VoxPopuli, 43 óra; modellkártya-licenc nem ellenőrzött); Coqui `tts_models/hr/cv/vits` (harmadik fél listázása, nem ellenőrzött); Piper: nincs hr hang |
| Licencek (raw LICENSE) | espeak-ng GPL-3 (a „vagy újabb” nem ellenőrzött); misaki Apache-2.0; OpenCC Apache-2.0; régi Piper MIT; `piper1-gpl` GPL-3 |
| Piper-hangok licence | hangonként nem ellenőrzött; a NY-3 belépési feltétele |
| MMS aligner nyelvszáma | Meta 1130, a HF-átalakítás lapja 158; nem blokkoló (D4), a NY-4-ben ellenőrizendő |

Részletes jelentés: `CFA4-AI-NYELVI-LEFEDETTSEG-NY0-JELENTES-2026-12-12.md`.

## 8. NY-2b: a Piper-nyelvek kiejtése és szintézise (tervmódosítás, 1.2)

**Miért:** a magyar Piper-hang konfigja `phoneme_type: espeak`, `espeak.voice: hu` (a `hu_HU-anna-medium.onnx.json`-ból, 2026-12-18). A Piper-hangok az espeak-ng fonémáin tanultak, ezért egy saját G2P csak akkor szólna jól, ha pontosan az espeak-ng kimenetét adná. Ráadásul a repóban ma nincs Piper/VITS szintézis (a `crates/tts` csak Kokoro-t tud, az pedig a 35 nyelvből 7-et). Az 1.1 NY-2 sora („szövegelőfeldolgozás, G2P nyelvenként”) ezt nem tartalmazta.

**Döntés (István, 2026-12-18, kártya: „espeak-ng külön folyamatban”):** a Piper-nyelvekhez a kiejtést az **espeak-ng** adja külön folyamatban, és kell egy **Piper/VITS szintézis-worker**. Jóváhagyva 2026-12-19 (R1.2a szerinti kifejezett „mehet”).

| Fázis | Tartalom | Átvételi feltétel |
|---|---|---|
| NY-2a (kész, #207, #211) | magyar szövegnormalizálás (`hu.rs`) | beolvadt |
| NY-2b-0 | Ellenőrzés: espeak-ng verzió és licenc (a `COPYING` GPL-3; a „vagy újabb” és a csomagolt adatfájlok licence még nem ellenőrzött), Ubuntu 26.04-es csomag, hívási mód (processz, nincs `unsafe`), Piper-hangok hangonkénti licence (`MODEL_CARD`), Piper `phoneme_id_map` formátum | jelentés a terv fejezeteként |
| NY-2b-1 | `espeak-ng` hívó réteg: processz-hívás időkorláttal és kimeneti korláttal, `Result`, nincs pánik; a normalizált szöveg megy be, IPA megy ki | tesztek hamis (`PATH`-on lévő) és valódi espeak-ng ellen; magyar mintamondatok aranyfájlja |
| NY-2b-2 | Piper/VITS szintézis-worker az AI_modules-ban, az SDK worker-protokoll szerint (a protokollt nem módosítja; ha módosítani kellene, az külön SDK-PR és külön jóváhagyás, §3c) | a `hu_HU` hang a felhasználó által letöltött modellel szól; CPU-n; minimumgép-mérés |
| NY-2b-3 | A többi Piper-nyelv bekötése: nyelvenként normalizáló (NY-2a mintájára) + espeak-ng nyelvkód | nyelvenként golden-tesztek, a lefedettségi tábla frissül |

**Nem ez:** a Kokoro-nyelvek (en, es, fr, it, pt-br, ja, zh) G2P-je; azt a Kokoro saját fonémakészlete szabja (a `phonemize.rs` angol), külön kérdés. A modellt a CFA4 nem terjeszti, a felhasználó tölti le az első használatkor (VISION, projekt-döntés).

**Nyitott a NY-2b-0-ban:** az espeak-ng pontos licencfeltételei, és hogy Rust-portolás (R5.4) szükséges-e (alapértelmezés: nem, külön folyamat, Rust-interfész mögött).

## Változásnapló
| Dátum | Változás |
|---|---|
| 2026-12-12 | Első tervezet. |
| 2026-12-12 | 1.0 véglegesítve: István jóváhagyta, D1–D5 elfogadva. |
| 2026-12-12 | 1.1: NY-0 eredmények (7. fejezet); D3 → D3′ (nincs MMS-TTS horvátra), új D6; István jóváhagyta. |
| 2026-12-18 | 1.2 tervezet: 8. fejezet (NY-2b: espeak-ng külön folyamatban + Piper/VITS worker a Piper-nyelvekhez); jóváhagyásra vár. |
| 2026-12-19 | 1.2 véglegesítve: István jóváhagyta (8. fejezet, NY-2b). |

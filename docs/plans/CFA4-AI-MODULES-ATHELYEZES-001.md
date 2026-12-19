# CFA4-AI-MODULES-ATHELYEZES-001: az AI-kód áthelyezése a CFA4-AI_modules repóba

> **Kanonikus példány: [CFA4-Plans `CFA4-editor/docs/plans/CFA4-AI-MODULES-ATHELYEZES-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-AI-MODULES-ATHELYEZES-001.md); ez a másolat nem érvényes** (a CFA4-Plans-ban a másik tároló példánya a legfrissebben elfogadott; István, 2026-12-19, CFA4-PLANS-DUPLIKACIO-001 10. fejezet). A szöveg alatta változatlan.


> **Állapot:** JÓVÁHAGYVA (István, 2026-12-06) · **Dátum:** 2026-12-06 · **Készítette:** Claude (projekt-szál)
> **Hely:** jóváhagyás után `docs/plans/`, a gazda olvasztja be (R1.14a). A párhuzamos, régebbi tervezet törölve; ez az érvényes. A nyitott kérdésekre a 7. pont javaslatai érvényesek (István jóváhagyta). Modelleket a CFA4 nem terjeszt; a felhasználó tölti le, az első használatkor, a licenc elfogadása után. FFmpeg-et nem töltöttem le.

## 1. Szabályok, amelyekből a terv kiindul

1. **Az AI-alkalmazások és az AI-kód helye a CFA4-AI_modules, nem a CFA4-editor** (István, 2026-12-06).
2. **A terv előbb Markdown, jóváhagyás után `docs/plans`** (R1.14a).
3. **Két beolvasztási gazda van:** az AI-val és a CFA4-AI_modules-szal foglalkozó munkát az AI_modules gazdája olvasztja be, minden mást a másik gazda. A „Gazda: …” issue-t mindig a megfelelő repóban nyitom (AI → CFA4-AI_modules, egyéb → CFA4-editor). Én soha nem olvasztok be (R1.7, coordination §2.3).
4. Egy PR = egy téma (R1.6); új ág friss `main`-ből (R1.5); nyitott PR ágára nem építek (R1.5); idegen PR-hoz nem nyúlok (R1.8).
5. Soha ne omoljon össze (R2.x), GPL-3.0-or-later, rétegezés (`cargo xtask layers`), gyártósemlegesség: mindegyik fázisra érvényes.
6. A felhasználó felelőssége a modell felhasználói feltételeinek megismerése; a CFA4 csak azt ellenőrzi, hogy az elfogadás megtörtént-e (`AiStore::license_accepted`: elfogadás nélkül nincs futtatás, nincs néma tartalék).

## 2. Amit találtam (ellenőrzött tények)

**CFA4-editor (`main`, 2026-12-06):**

| Hely | Mi ez | Méret |
|---|---|---|
| `crates/speech/` | `Transcriber` trait, Whisper (candle, szóidők, DTW), Silero VAD (tract), Whisper-katalógus (`models.rs`), `mel`, `diarize` (klasszikus, modell nélkül), `prefilter`, energia-alapú `vad` | ~3030 sor |
| `crates/store/src/ai.rs` + `ai/tests.rs` | a PG-3 `ai` séma Rust-oldala: AI-jobok, modellregiszter, licencelfogadások | 424 + 130 sor |
| `crates/engine/src/transcript.rs`, `silence.rs`, `settings.rs`, `lib.rs` | a gazda-oldal: `transcript.*` és `silence.*` parancsok, modellletöltés indítása, `Settings.transcriber`, `whisper_model` | 508 + 736 sor (a silero-s rész ~100) |
| `crates/tts/` (Kokoro, feature `kokoro`) | neurális hangok; a formáns hang és a `tts-text` modell nélküli | |
| `apps/cfa4`, `apps/cfa4-cli` | `whisper` feature továbbítása | |
| `python/cfa4_qt/` | `silence_dialog.py`, Text/TTS panelek (UI) | |

- **A `store().ai()` API-t az editorban senki nem hívja** a `store` crate-en kívülről (grep: csak a saját tesztjei). Az áthelyezése tehát nem érint hívót.
- A `whisper` és `silero` feature **alapból ki van kapcsolva és a kiadásokban sincs benne** (docs/gaps.md G19). A kivezetés kiadási viselkedést nem változtat.
- **Nyitott editor-PR nem módosítja** ezeket a fájlokat (87 nyitott PR fájllistáját átnéztem: csak dokumentum-PR-ok, pl. #151, #131, #39, érintik az AI-t).
- A CFA4 már így is a külső AI-világra készül: a `cfa4-sdk` repó a worker-protokollt (JSON-lines, v3), a manifest-sémát és a `cfa4-ai-protocol` Rust crate-et tartalmazza (MIT OR Apache-2.0), az ADR 0008 (AI_modules) pedig a worker-alapú AI-réteget.

**CFA4-AI_modules (`main`, 2026-12-06):**

- Régi, külön történetű másolat (56 crate, 2026-11-15-i alap). A `crates/speech` itt **régebbi**: nincs `prefilter` és nincs Silero. A `crates/store` itt még nem tartalmaz `ai`, `cache`, `mirror` modult. Itt van viszont az `ai-models` crate (modellkezelő MM-F1…F3 első része, 1740 sor), az `accel` és a `conlang`, a `docs/ai/` és az ADR-0008-ai-processing-layer.
- Nyitott PR-ok (10): #84, #83, #81, #79, #74, #72 (tervek másolása, márkanév-javítás), #76 (Dependabot), **#68** (SYNC-1), #52 (ACS-4/5/7), #17 (régi doksi-jelzés).
- **#57 és #63 már be van olvasztva** (`merged=true`): a #57 a Silero VAD terve és a modellkezelő terve (CFA4-MODEL-MANAGER-001 1.0), a #63 az `ai-models` crate MM-F1. Nincs velük teendő, csak az alap (lásd §5).
- **#68 (SYNC-1):** az editor `main`-jét hozza be az AI_modules-ba: 3458 fájl, +1,03 M sor, közös ős nélkül (`-s ours`), 151 crate. Az AI-specifikus crate-ek (`ai-models`, `accel`, `conlang`) megmaradnak. Az ADR-0008 száma ütközik (AI: `ai-processing-layer`, editor: `cfa4-audit`). A PR leírása szerint a nyitott AI-PR-okat erre kell alapozni.

## 3. Alapkérdés: merre mutasson a függés?

Az editor nem függhet az AI_modules forrásától (két repó, egymásba mutató függés = kör), és az AI-kód nem maradhat az editor folyamatában, ha az editor „AI-mentes”. Három lehetőség:

| | Lehetőség | Előny | Hátrány |
|---|---|---|---|
| **A** | **Worker-határ** (`cfa4-sdk` protokoll): az AI_modules workert ad, az editor csak gazda-oldali kliens (`WorkerTranscriber`, jobállapot, modellállapot, UI) | tiszta határ; modell nem kerül az editor folyamatába; az ADR 0008 és a sdk már erre épül; az editor AI nélkül is teljes | folyamatok közti hang-átvitel (osztott memória) és indítási késleltetés: mérni kell a referenciagépen (R5.4) |
| B | Cargo git-függés az editorból az AI_modules crate-jeire | a mostani kód változatlanul használható | kör, ha az AI_modules is az editorra épül; két repó verziózása összefonódik |
| C | Marad minden az editorban, az AI_modules csak dokumentáció | nincs munka | ellentmond István szabályának |

**Javaslat: A.** Az AI_modules egyirányban függ az editortól (a kis alapcrate-ekre: `cfa4-time`, `cfa4-project`, `cfa4-frame` stb., rögzített commit-ra), az editor pedig csak a protokollon át beszél az AI-val.

## 4. Mi mozdul, mi marad

| Elem | Cél | Indok |
|---|---|---|
| Whisper (`speech/src/whisper/`), Silero (`vad/silero.rs`), `models.rs` (Whisper/Silero-katalógus, letöltési rekordok), `prefilter`, a hozzájuk tartozó tesztek és az `examples/transcribe.rs` | **AI_modules** (worker) | modellalapú |
| `Transcriber` trait, `FixedTranscriber`, szószint-típusok | **marad** (editor) | a gazda-oldal szerződése; a `Transcript` típus már a `cfa4-project`-ben van |
| energia-alapú `vad` (csendeltávolítás), `mel`, `diarize` | **marad** (editor) | klasszikus DSP, modell nélkül (a `silence.rs` fejléke szerint ez nem AI-funkció, D1). *Megerősítendő, 7.2.* |
| `store/src/ai.rs`, `ai/tests.rs` | **AI_modules** (külön crate, pl. `cfa4-ai-store`) | AI-jobtár, modellregiszter, licencelfogadás; hívója nincs |
| `ai` PG-séma migrációi (`migrate.rs`) | **marad** a közös `store`-ban, a Rust-API megy | a migrációs lista csak hozzáfűzhető; a séma a közös infrastruktúra része. *Megerősítendő, 7.3.* |
| `engine/src/transcript.rs`, `silence.rs` silero-ága, `settings` | **marad** (editor), de belső hívás helyett protokollhívás | az „minden parancs” szabály: a parancs az editoré, a munka a workeré |
| Kokoro (`tts` `kokoro` feature, `tts/src/kokoro/`) | **AI_modules** (4. fázis) | neurális |
| `tts` formáns hang, `tts-text` | **marad** | modell nélküli |
| Qt-panelek (`silence_dialog.py`, Text, TTS) | **marad** (editor) | UI a gazda-oldalon; a modellkezelő UI terve (`qt6-ai-felulet.md`) külön téma |
| AI-tervek (`docs/plans/*AI*`, `MEDIA-INTELLIGENCE`, `DEV-OPENSET-LLM` stb.) | **AI_modules `docs/plans/`**, az editorban csak hivatkozás | az AI_modules #72, #81, #83, #84 már másolja őket; a másolás utáni törlés külön, jóváhagyott lépés |
| `ai-models` (modellkezelő) | **marad** az AI_modules-ban | a Whisper/Silero-katalógus ide olvad be (egy hely a modelleknek) |

## 5. Mi legyen a #68-cal, a #57-tel és a #63-mal

- **#57 és #63:** már beolvasztva, nincs teendő. A rájuk épülő munka az `ai-models` crate-re épül, ami az AI_modules-ban marad. Ha a #68 a `main` tartalmát lecseréli, az `ai-models` és a `docs/ai` megmarad (a PR leírása szerint így készült).
- **#68:** itt kell **István döntése**, mert a PR leírása szerint egy korábbi döntés (A opció) alapján készült, az új szabály pedig az AI-kód elhelyezéséről szól.
  - **Javaslat:** a #68-at **tartsuk meg nyitva, és ne olvasszuk be**, amíg István nem dönt. A teljes editor másolata az AI_modules-ban (151 crate, +1 M sor) duplikálja az egész kódbázist: két másolat sodródik szét, és az „AI-kód az AI_modules-ban” szabály helyett „minden kód két helyen” lenne.
  - **Ha István az A opciót (teljes másolat) megtartja:** a terv ugyanígy működik, csak az 1. fázis változik (nincs alapcrate-függés, a másolat az alap), és a szinkron-ütemezést külön kell szabályozni.
  - A #68-at nem zárom le és nem nyúlok hozzá (R1.8): a döntés után az ágat a gazda vagy a PR tulajdonosa kezeli.
- **#52 (ACS) és a többi tervmásoló PR:** nem függnek ettől a tervtől; ne torlódjon rájuk újabb munka, amíg a #68 nincs eldöntve (az AI_modules gazdája dönt a sorrendről).

## 6. Fázisok és sorrend

Szabály: **előbb létrejön az új hely, utána tűnik el a régi**; így soha nincs olyan állapot, hogy a funkció sehol sincs. Minden fázis külön PR, külön téma, friss `main`-ből; a következő csak az előző beolvasztása után indul.

| # | Fázis | Repó | Gazda | Függ |
|---|---|---|---|---|
| 0 | Jóváhagyás: ez a terv, és a #68 döntése (7.1) | | István | |
| 1 | AI_modules alap: a döntés szerinti alap (pinnelt függés vagy #68), CI zöld | AI_modules | AI-gazda | 0 |
| 2 | `speech` AI-része (Whisper, Silero, katalógus, prefilter, tesztek) az AI_modules-ba, **worker-binárisként** a `cfa4-sdk` protokollal; a modellek letöltése a modellkezelőn (`ai-models` + `cfa4-fetch`) át, a felhasználó parancsára, licenc-elfogadással | AI_modules | AI-gazda | 1 |
| 3 | Editor-oldali kliens: `WorkerTranscriber` a `Transcriber` trait mögött, a `transcript.*` és a `silence.*` (silero) parancsok protokollhívásra állítva; a belső ág még megmarad (feature mögött), **egyenértékűségi teszt** (ugyanaz a hangfájl, ugyanaz az átirat/szóidők) | editor | másik gazda | 2 |
| 4 | Az editorból a belső Whisper/Silero kivezetése: `whisper`/`silero`/`speech-download` feature-ök, `candle`/`tract` függés, Whisper-katalógus, `prefilter`, a tesztek; `docs/transcripts.md` és `architecture.md` frissítése; regressziós teszt, hogy a csendeltávolítás (klasszikus vad) és a `Transcriber` trait AI nélkül fut | editor | másik gazda | 3 beolvasztva és a teszt zöld |
| 5 | `store/src/ai*` az AI_modules `cfa4-ai-store` crate-jébe; az editorból a `ai()` API és a modul törlése (a migráció marad) | AI_modules, majd editor | AI-gazda, majd másik | 1 |
| 6 | Kokoro (neurális TTS) ugyanígy: worker az AI_modules-ban, kliens az editorban, kivezetés | mindkettő | mindkettő | 2–4 mintája |
| 7 | AI-tervek és `docs/ai` egyetlen helye az AI_modules; az editorban hivatkozás; elavult másolatok törlése | mindkettő | mindkettő | 0 |

Minden fázis végén: a megfelelő gazda-issue (7.4) a beolvasztandó PR-ral; a kész PR „Ready for review”.

## 7. Döntések, amelyeket kérek (javaslattal)

1. **Függés iránya és a #68** (3. és 5. fejezet). Javaslat: A (worker-határ), a #68 marad nyitva, nem olvad be; alternatíva: teljes másolat.
2. **A klasszikus `diarize`, `mel` és energia-`vad` marad az editorban** (nem AI, modell nélküli). Javaslat: marad.
3. **Az `ai` PG-séma migrációi maradnak a közös `store`-ban**, csak a Rust-API megy. Javaslat: marad (a migrációs lista csak hozzáfűzhető).
4. **Gazda-issue-k:** minden fázisnál egy „Gazda: …” issue, a megfelelő repóban (AI → AI_modules, egyéb → editor), a beolvasztandó PR-okkal. Javaslat: így.
5. **Mérés:** a 3. fázisban a worker-határ késleltetését és a hangátvitelt a referenciagépen mérem (R5.4, `docs/development/reference-machine.md`); ha a határ lassítja a CFA4-et, a fázis megáll, és visszajövök ide.

## 8. Kockázatok

- **Folyamathatár-teljesítmény:** hosszú hang átvitele; enyhítés: osztott memória (a `cfa4-ai` Python csomag és a protokoll ismeri), mérés a 3. fázisban. *Nem ellenőriztem, hogy a `cfa4-ai-protocol` Rust crate ma tud-e osztott memóriát; ezt a 3. fázis első lépése tisztázza.*
- **Két repó verziózása:** a protokoll- és manifest-verzió kompatibilitását a `cfa4-sdk` sémái és tesztjei védik; a worker és a kliens verzióegyeztetést kötelezően ellenőrzi.
- **Sodródás:** az AI_modules régi `speech`/`store` másolata elavult; a 2. és az 5. fázis ezeket cseréli le, nem tartja párhuzamosan.
- **Licenc:** a Whisper (MIT) és a Silero (MIT) súlyait a CFA4 nem terjeszti; a manifest négy licencmezője és az `AiStore` licencelfogadása marad az egyetlen kapu. A worker-kód GPL-3.0-or-later (AI_modules), a protokoll MIT OR Apache-2.0 (sdk).
- **Rétegezés/xtask:** az editor `xtask layers` listájából a kivezetett crate-ek soraival együtt kell a változtatás; az AI_modules `xtask`-ja a saját rétegeit ismeri (`accel`, `conlang`).

## 9. Átvételi feltételek (fázisonként)

Minden fázis: `cargo xtask ci`, `cargo test --workspace --exclude cfa4-ui --release`, Python-ellenőrzések, `cfa4-full-validation` címke és zöld teljes validáció a „kész” jelzés előtt; PR-bizonyíték a szűretlen napló (R6.3); `Munkamenet:` sor a PR-ban, `Claude-Session:` sor a commitokban (R1.9).

## 10. Jóváhagyás

Amíg István nem írja: **„jóváhagyva”** vagy **„mehet”**, kód nem mozdul és PR nem nyílik. Jóváhagyás után ez a fájl változatlanul kerül a `docs/plans/` alá (külön, erre nyitott PR-ban), és a 1. fázissal indulok.

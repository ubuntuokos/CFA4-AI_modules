# CFA4-MEDIA-INTELLIGENCE-001 — F0.2 komponensleltár 0.1 (JÓVÁHAGYVA 2026-11-25)

> **Kanonikus példány: [CFA4-Plans `CFA4-editor/docs/plans/CFA4-MEDIA-INTELLIGENCE-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-MEDIA-INTELLIGENCE-001.md); ez a másolat nem érvényes** (az összevont projekt-tervfájl fejezete lett; István, 2026-12-19, CFA4-PLANS-DUPLIKACIO-001 10. fejezet). A szöveg alatta változatlan.


**Státusz:** felmérés, István jóváhagyta 2026-11-25-én. **Nem PR, nem a repóba kerül** (István szabálya: tervek és felmérések jóváhagyásra .md-ben).
**Készült:** 2026-11-24, a `main` fe96750a állapotán, csak olvasással; kódot nem futtattam és nem módosítottam.
**Kapcsolódás:** [`CFA4-MEDIA-INTELLIGENCE-001-VEGREHAJTASI-TERV-0.1.md`](CFA4-MEDIA-INTELLIGENCE-001-VEGREHAJTASI-TERV-0.1.md) F0.2 (DEV-01), a FINAL 2.0 (`docs/plans/`) alapján.
**Módszer:** crate-README-k, `lib.rs` nyilvános elemei, a `migrate.rs`, a `docs/transcripts.md` és a `docs/qt-parity.md` olvasása. Ami így nem látszik, „nem igazolt”-ként van jelölve. A „kész” szó itt azt jelenti: **a forrás alapján megvan**, nem azt, hogy mérés igazolja (VISION 2.5).

## 1. Összefoglaló

A Media Intelligence (MI) építőkockái közül **négy megvan, három részben, kettő nincs**:

| Építőkocka | Állapot | Hézag az MI szempontjából |
|---|---|---|
| Beszédfelismerés, szóidők | **megvan** (`cfa4-speech`, `transcript.*`) | magyar WER nincs mérve; átirat csak `.fcproj`-ban, nem indexben |
| Jelenethatár | **megvan** (`clip.sceneEditDetection`) | csak szerkesztési műveletként (vágás, marker), nincs index-kimenete |
| Feladatsor, ütemezés | **megvan** (`cfa4-tasks`, `tasks` séma) | `kind = index` feladatfajta nincs definiálva |
| Modellnyilvántartás, licenc | **megvan** (`ai.model`, `ai.license_acceptance`) | beágyazó modell még nincs bejegyezve |
| PostgreSQL-tároló | **részben** (`tasks`, `ai`, `cache` séma kész) | **`mi` séma és pgvector-kezelés nincs** |
| Objektumkövetés | **részben** (`cfa4-objtrack`: SORT) | csak követő; detektor nincs |
| Homokozó | **részben** (`cfa4-sandbox`) | a README szerint **még egyetlen folyamat sem alkalmazza** (motor: B3, médiahost: B4) |
| Média-azonosság | **részben** (`MediaIdentity`) | 64 bites gyors ujjlenyomat, nem kriptográfiai tartalomhash |
| Qt6 MI-panel, keresés | **nincs** | csak a Text ▸ Transcript tab és a Project lista keresése |
| Vizuális/hang beágyazás, OCR, objektumdetektor | **nincs** | modellek F3-ban, felhasználói letöltéssel |

## 2. Komponensek részletesen

### 2.1 Beszéd (`crates/speech`, `cfa4-speech`)
- **Van:** `Transcriber` trait (mono 16 kHz bemenet, szóidős `Transcript` kimenet), `FixedTranscriber` teszthez, Whisper candle-on CPU-n (feature `whisper`, alapból ki), Silero VAD (feature `silero`, tract, a modell nem csomagolt, SHA-256-tal ellenőrzött), `prefilter` (csak beszédszakaszokat ad a Whispernek), MFCC-klaszteres beszélőcímkék (`diarize`), `word_error_rate` függvény, `models` (modellkatalógus rögzített revízióval).
- **Hézag:** a magyar WER nincs mérve a repóban (nem találtam magyar korpuszt vagy mérést); a Whisper a kiadásokban ki van kapcsolva (G19, `docs/gaps.md`); a diarizáció klasszikus MFCC-klaszterezés, pyannote-szintű minőséget nem feltételezhetünk.
- **MI-hasznosítás:** az MI-ASR adapter a `Transcriber`-re épül; a `word_error_rate` újrahasználható az F0.6 benchmarkban.

### 2.2 Átirat és keresés a projektben (`docs/transcripts.md`, `crates/engine/src/transcript.rs`)
- **Van:** az átirat média-elemhez kötött (`Project::transcripts`, `.fcproj` v9 óta), szavanként `Tick` időkkel, beszélővel, megbízhatósággal; `transcript.generate/set/inspect/search/…` parancsok.
- **Hézag:** a `transcript.search` **kifejezés-egyezés** egy szekvencia szóindexén (kis/nagybetű és írásjel nélkül, az utolsó szó előtag lehet); nincs ragozás-, ékezet- vagy szinonimakezelés, nincs projektközi keresés, nincs rangsor.
- **MI-hasznosítás:** a `.fcproj` átirat a **hiteles forrás** (FINAL 2.0 §6: a `mi` származtatott, eltérésnél a projektfájl nyer); az indexelő ebből és az ASR-kimenetből épít.

### 2.3 Jelenethatár (`crates/engine/src/scene_detect.rs`, `cfa4_render::scene`)
- **Van:** `clip.sceneEditDetection` háttérjobként, csökkentett méretű kockák összevetésével; az eredmény egy visszavonási lépésben vágás, alklip vagy marker.
- **Hézag:** a kimenet szerkesztési művelet, nem index-szegmens; az algoritmus a kiadott timeline-klipekre fut (szekvencia-képkockák), nem a nyers médiára.
- **MI-hasznosítás:** a `cfa4_render::scene::SceneDetector` újrahasználható az indexelőben; a jelenet-szegmenseket `mi.segment` sorokként kell kiadnia.

### 2.4 Objektumkövetés (`crates/objtrack`)
- **Van:** SORT (IoU, magyar módszer, Kalman), determinisztikus, ellenséges bemenetre védett, csak `cfa4-geom`-függőség.
- **Hézag:** detektor nincs; az Object Mask projekt (OBJECT-MASK-PLAN-001) tulajdona, a MI csak olvasóként hivatkozhat rá (coordination §2.8).

### 2.5 Feladatsor (`crates/tasks`)
- **Van:** osztályok (P0 interaktív, R render, P1 háttér, P2 spekulatív), erőforrás- és GPU-memória-keretek, napló, ütemező, `AiFloor`/`RamProfile` (az AI alsó határa).
- **Hézag:** az `index` feladatfajta és a hozzá tartozó ellenőrzőpont-szerkezet nincs definiálva; az indexelés „P2, kérésre P1” szabálya csak terv (TASKSTORE §4).

### 2.6 Tároló (`crates/store`)
- **Van:** `tokio-postgres` + `deadpool`, `cfa4-db-setup` (PostgreSQL 18, `cfa4` klaszter, Unix-socket), migrációk fel- és lefelé, tranzakcióban, advisory lockkal. Sémák: **`tasks`, `ai`, `cache`**. `ai.model` (egy modellnyilvántartás: sha256, család, revízió, négy licencmező, állapot), `ai.model_use`, `ai.license_acceptance`, `ai.job`.
- **Hézag:** **nincs `mi` séma**, nincs pgvector-ellenőrzés, `halfvec`, modellenkénti részleges HNSW-index, nincs `cfa4_owner_mi` szerep (DATA-PG D-6). A szerkezet viszont adott: egy migráció tulajdonos komponensenként (PG-001 §6).

### 2.7 Útválasztó és homokozó (`crates/route`, `crates/sandbox`)
- **Van:** `cfa4-route`: család-alapú táblázat (`display`, `codec_*`, `ai`, `compute`), eszközleltár (GPU/NPU/CPU), előnyök, döntés indoklással. `cfa4-sandbox`: Landlock + seccomp profilok folyamatfajtánként.
- **Hézag:** a homokozó README-je szerint **még egyetlen folyamat sem alkalmazza** (a motor B3, a médiahost B4 fázisban). Ezért az MI AI-workerei **nem támaszkodhatnak** a homokozóra, amíg az B3-ig el nem készül: ez **függőség** az F3-hoz (modellworkerek), nem F1/F2-höz.

### 2.8 Média-azonosság (`crates/project`, `MediaIdentity`)
- **Van:** a hivatkozott fájl méretét és egy gyors, 64 bites ujjlenyomatot (méret + az első és az utolsó MiB hash-e) őrzi az importáláskor; relinkeléshez szolgál.
- **Hézag:** a FINAL 2.0 `ContentHash`-e és a DATA-PG `mi.asset(hash_alg, content_hash)` kulcsa **erősebb azonosítót** feltételez. A 64 bites részleges ujjlenyomat ütközhet (különböző fájlok, azonos eleje és vége), ezért önmagában nem elég `UNIQUE` kulcsnak. Stabil **projektazonosítót** (`project_id`) a `crates/project/src/lib.rs`-ben nem találtam (DATA-PG 4.5 is nyitottnak jelöli).

### 2.9 Qt6 felület (`python/cfa4_qt/`)
- **Van:** Text ▸ Transcript és Captions tab (`panels/text.py`), Project lista (`panels/project.py`, `media_browser.py`), `tasks.py` panel, Source Monitor/Timeline (`monitor.py`, `timeline.py`), `control.py` (automatizálás), parancs-alapú vezérlés a `cfa4-cli serve`-en át.
- **Hézag:** **MI-panel nincs**; a keresés a Project listában szűrő, nem index.

## 3. Hézaglista az F0 további lépéseihez

| # | Hézag | Súly | Hova kerül |
|---|---|---|---|
| L1 | `mi` séma, pgvector, `cfa4_owner_mi`, `kind = index` | F1 előfeltétel | F0.4 sémajavaslat |
| L2 | Erős tartalomhash és stabil `project_id` hiánya | **F1-et érintő döntés** | F0.4; kérdés a DATA-PG projektnek (coordination §2.8) |
| L3 | Magyar WER és Recall@K mérés nincs | F2 kapu (G2) | F0.6 |
| L4 | `transcript.search` csak kifejezés-egyezés | F2 | F0.7 magyar lekérdezési réteg |
| L5 | Homokozó nem alkalmazott | F3 függőség | F0.5 licenc-/biztonsági ütemezés, SECURITY-001 B3 követése |
| L6 | Beágyazó, OCR, hangmodell nincs bejegyezve az `ai.model`-ben | F3 | F0.5 |
| L7 | Scene detect csak szerkesztési művelet | F2 | F0.3 crate-térkép |
| L8 | Whisper a kiadásokban ki van kapcsolva (G19) | F2 kiadhatóság | F0.6; kérdés a kiadási tervnek |

## 4. Amit nem vizsgáltam (nyitott)

- A `cfa4-fetch` modellletöltő és a modellkezelő (CFA4-MODEL-MANAGER-001) tényleges állapota: csak a README-hivatkozásból ismert.
- A CFA4-AI_modules tároló ADR 0008 AI-rétege és a worker-protokoll: ez a munkamenet csak a CFA4 tárolót olvasta.
- A tényleges teljesítmény (Whisper CPU-sebesség, index-építési idő, memória) a referenciagépen: **mérés nem történt** (F0.6).
- Az ACS-erőforráskezelő specifikációja (a repóban nincs).

## 5. Javaslat

1. Hagyd jóvá ezt a leltárt (vagy jelezd a kifogást).
2. Folytassam az F0.3-mal (crate-térkép, `cargo xtask layers` szerint) és az F0.4-gyel (`mi` sémabővítés). **Az L2 (tartalomhash és `project_id`) döntést igényel tőled, mert a DATA-PG projektet érinti.** Az F0.4-ben három változatot írok le, ajánlással.
3. Ezek is .md fájlok maradnak jóváhagyásra; a repóba semmi nem kerül, amíg nem engeded.

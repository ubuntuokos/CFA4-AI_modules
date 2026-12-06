# CFA4-AI-200-TERV-002 – A 200-as lista összevetése és az új AI-terv

> Egyesített dokumentum: a korábbi párhuzamos `CFA4-AI-200-UJ-TERV-001.md` „32 képesség” szemlélete, ütközéstáblája, hangminta-felmérése és döntései beépültek ide (2026-11-27); az a fájl megszűnt.

**Állapot:** **VÉGLEGES** (v1.0, István jóváhagyta 2026-11-27; D1–D13 elfogadva) · **Kérte:** István · **Forma:** `.md` fájl, nem PR (István szabálya) · **Implementáció és PR csak külön indítási engedéllyel** (a kapuk szerint, ADR-0008).

Kísérő fájl: [`cfa4-ai-200-osszevetes.csv`](cfa4-ai-200-osszevetes.csv), a 200 sor típusonkénti összevetése (üres helyek, jelöltek javaslat szerint, motorcsalád, kapu).

---

## 0. A lényeg egy oldalon

1. **Összehasonlítani nem kell tovább: a terv a kiválasztottakat és a kizártakat adja (7.6, 7.7).** A feltöltött 200×5-ös lista nem új tartalom, hanem a meglévő besorolás forrása.** A 200 típus neve és sorrendje azonos a `cfa4-ai-200-tipus-besorolas.csv`-vel (az 1–4. sorban csak a zárójeles rövidítés hiányzik, például „(T2V)”). A listában szereplő 107 GitHub-repó pontosan megegyezik a `projektjeloltek.csv` 107 sorával, egy sem hiányzik, egy sem több. A besorolás „Jelölt repók” oszlopa a 200 típusra egyetlen eltérés nélkül ugyanazt a repóhalmazt adja, mint a feltöltött lista kitöltött helyei.
2. **A lista 1000 helyéből 904 van kitöltve, 96 üres** („HIÁNYZIK”), 43 típusban. A 96-ból 34 az M1 (videódiffúzió), 17 az M7 (procedurális animáció), 14 az M4 (képjavítás) motorcsaládban van. Az üres hely nem hiba: sok típusnak nincs és nem is kell neki önálló modell-repó (lásd 2.3).
3. **Az igazi hiány nem az üres hely, hanem az, hogy 36 típusnak nincs használható jelöltje.** Itt „használható” az, ami a `projektjeloltek.csv` szerint elsődleges, tartalék vagy értékelendő Rust. Ebből 3 típus teljesen üres (181, 182, 185), 33-nak csak „referencia” vagy „kihagyás” jelöltje van.
4. **A hibrid architektúra-dokumentum alapelve egyezik az ADR 0008-cal** (nem 200 alrendszer, hanem egy közös réteg és képességazonosítók). **Négy ponton ütközik** vele (MLT/FFmpeg mint háttér, SQLite, automatikus CPU-tartalék, TensorRT az első körben), és **két javaslata új** (időbeli konzisztencia mint külön réteg, előnézet / háttér / végleges üzemmód).
5. **A Rust–YouTube kutatás nem az AI-réteg tárgya.** A letöltő-ágát a CFA4 saját terve tiltja (YouTube-letöltés nincs, V-9). Használható része: hivatalos Data API-s feltöltés, és ötletforrás a felirat- és szinkronfunkciókhoz.
6. **Az öt hangminta használható és be van építve a tervbe** (6. pont): VAD, hangosság, csúcs- és túlvezérlés-észlelés, sztereó–mono kompatibilitás, ütemmérés. István megerősítette: a mintákat **szabadon, de csak tesztelésre** lehet használni; a repóba, terjesztésbe és modelltanításba nem kerülhetnek (6.3).

7. **A „200 típus” nem 200 fejlesztési feladat.** A besorolás szerint 32 önálló képesség, 124 változat, 21 sablon, 13 kísérleti, 5 architektúra-címke, 2 üzemmód, 2 kihagyás és 1 szabályzatköteles. Az új terv ezt kimondja alapelvnek: a motor **32 képességet** ismer, a 200 típus keresési és menücímke, a képesség egy előbeállítása (7.2).

**Amit jóvá kell hagynod:** a 8. pont egységes döntési listája (12 pont, mindegyiknél ajánlás). A 7. pontban a terv lényege, a 9. pontban az ütközések.

---

## 1. Mit olvastam, mivel vetettem össze

| Feltöltött fájl | Tartalom | Mihez vetettem |
|---|---|---|
| `AI_videogeneratorok_200_funkcionalis_tipus_nevek.md` | 200 típusnév | `200-tipus-besorolas.csv` |
| `AI_videogeneratorok_200_tipus_Rust_Python314_kiirt_URLekkel.md` | 200×5 projekthely, Python 3.14-es állapottal | `200-tipus-besorolas.csv`, `projektjeloltek.csv` |
| `hibrid_video_szerkeszto_ai_feldolgozo_architektura.md` | Rust-központú AI Processing Fabric javaslat | ADR 0008, ACS-terv, PostgreSQL-terv |
| `rust_youtube_applications_research.md` | 80 Rust–YouTube projekt | `CFA4-VIDEO-EXTERNAL-SOURCES-001`, `docs/marketing-tools.md` |
| 5 db `.wav` | beszéd- és hangminták | `hang-besorolas.csv`, V1-B Silero (CFA4 PR #1682, #1762) |

Az összevetés **gépi**: a 200×5 táblát és a CSV-ket szkripttel olvastam be, nem szemmel. A meglévő terveket a `CFA4-AI_modules` `main` ágából (e2746cb, 2026-11-16) olvastam. A még nem beolvasztott változtatásokat (modellkezelő-terv #57, ADR-0008 tisztítás #59, modellkezelő-kód #63) a projektmemória alapján vettem figyelembe, a szövegüket nem újraolvastam.

---

## 2. Eredmény az összevetésből: ami eltér vagy hiányzik

### 2.1 36 típus használható jelölt nélkül

A „használható” az, ami a `projektjeloltek.csv` „Javaslat” oszlopa szerint **Elsődleges, Tartalék vagy Értékelendő (Rust)**. A teljes listát a kísérő CSV adja; csoportosítva:

| Csoport | Típusok | Mi a baj |
|---|---|---|
| Vezérelt videógenerálás | 7 Sketch-, 18 Depth-, 19 Edge-, 20 Segmentation-to-Video | Csak referencia és „kihagyás” (COMFY, COMFY314) jelölt |
| Generatív szerkesztés | 74–79 (objektum beszúrás/csere, háttér- és jelenetcsere, szemantikus szerkesztés, helyi újragenerálás) | Csak referencia és COMFY/COMFY314 |
| Stílus és megjelenés | 81–90 | 81, 83, 84, 85: öt referencia és semmi más; 86–90: felerészben üres |
| Minőség, időbeli | 100 (HDR), 104 (hurok), 115 (stabilizálás), 116 (rolling shutter), 117 (deflicker) | 115–117 klasszikus algoritmus, Rust-megvalósítás kell |
| VFX | 131–136 | Részecske-, tűz-, folyadék-, időjárás-, robbanáseffekt: procedurális, nem modell |
| Sablonok | 168, 169 | Hír és zenei videó: M8 pipeline, nem repó |
| Tudományos | 181, 182, 185 | Nincs jelölt |

### 2.2 Eltérések, amelyek a meglévő tervet érintik

| # | Megállapítás | Következmény |
|---|---|---|
| E1 | A **COMFY** a `projektjeloltek.csv`-ben „Kihagyás”, a listában viszont **60 típus** helyei közül szerepel (és COMFY314 további 23-ban). István 2026-11-22-i döntése szerint a CFA4 maga telepíti és tartja karban a ComfyUI-t (A változat, ADR 0008 11. pont, PR #59). | A CSV „Kihagyás” besorolása elavult. A 60 típus nagy része ezért „jelölt nélküli”-nek látszik 2.1 szerint, holott a ComfyUI-n át elérhető. **Javaslat:** COMFY és COMFY314 átsorolása „Értékelendő (ComfyUI-worker)”-re (8. pont, D3). |
| E2 | A lista a „Python 3.14” mezőt **igazolatlannak** jelöli 676 helyen, 23 helyen „dokumentált”, 29-en „eltérő környezet”, 174 helyen Rust. Egy teljes futtatási teszt sincs. | A feltétel (Ubuntu 26.04 rendszer-Python) az ADR 0008 6. pontja szerint **nem akadály**: a workerek a `uv`-val rögzített interpreterrel futnak a közös PyTorch-környezetben. A mező **információ marad**, nem szűrő (7.3 pont). |
| E3 | A lista a licencet nem vizsgálta; a CSV licencoszlopa „emlékezetből, ellenőrizendő” volt. | **Megoldva 2026-11-27:** a 47 érintett repót élő GitHub-oldalról ellenőriztem (7.8 pont, `cfa4-ai-200-ellenorzes.csv`); 5 repónál az ellenőrzés nem sikerült. |
| E4 | GS (Inria Gaussian Splatting) 13 típus helyén szerepel, de ADR 0008 8. pont szerint **nem engedélyezett** (helyette gsplat, Apache-2.0). INSTANT csak CUDA, nem kereskedelmi, választható. DREAMER, HUN és VIDEOINP szintén „Kihagyás”, de használva van. | A típus–jelölt hozzárendelésben a gsplat lép a GS helyére (13 típus), a többinél a „Kihagyás” a jelölőnél marad. |
| E5 | A listában minden típushoz 5 hely „illik”, de a szám nem jelent 5 valós alternatívát: a hely gyakran ugyanaz a keretrendszer (COMFY, MOLD, BRAIN) több típusnál. | A hely nem minőségi mutató. A tervben a „használható jelölt” szám (2.1) a mérvadó. |

---

## 3. A hibrid architektúra-dokumentum az ADR 0008-hoz képest

### 3.1 Ütközések (kizárva) (a tulajdonosi döntések miatt a dokumentum nem fogadható el így)

**Elfogadva (István, 2026-11-27): a 3. pont javasolt feloldásai (K1–K6) érvényesek.** MLT/FFmpeg nem háttér, PostgreSQL SQLite helyett, nincs csendes CPU-tartalék, TensorRT későbbi kapuban, a modellkatalógus nem jelent terjesztést, az ONNX nem kötelező.

| # | A dokumentum szerint | A CFA4 eldöntött szabálya | Javasolt feloldás |
|---|---|---|---|
| K1 | Render & Export: **MLT + FFmpeg** | Az ADR 0008 6. pont: az FFmpeg tesztorákulum (és a tervezett `cfa4-ffmpeg` háttér a `cfa4-route` mögött), a `melt` csak teszt; „egyikük sem az AI-réteg motorja”. A CFA4-ben nincs MLT, az FFmpeg nincs linkelve | Az AI-réteg eredménye kész kép- vagy videóasset, a render és export a CFA4 saját csővezetéke. Az MLT-t nem vesszük át |
| K2 | Lokális nyilvántartás: **SQLite** | A PostgreSQL-terv (PG-0…PG-4), `cfa4-store`, István 2026-11-11: tokio-postgres + deadpool-postgres | PostgreSQL marad; SQLite nincs |
| K3 | CPU-fallback **automatikusan**, alternatív modell választása | István 2026-11-22: **nincs csendes tartalék**; hiányzó vagy megszűnt modellnél csak javaslatkártya | A Registry futtatás nélkül megmondja, mi futna és miért nem; a váltást a felhasználó hagyja jóvá, vagy a felület nyíltan jelzi |
| K4 | **TensorRT + CUDA** mint alapkomponens | Az ADR 0008 „első körön kívül”: TensorRT, CUDA IPC, osztott memória, több GPU, AMD/Intel | Későbbi kapu, külön döntéssel; a manifest futtatómezője már bírja |
| K5 | „**Több száz vagy ezer modell**” kezelése, modellek közti verseny mint fő szűk keresztmetszet | A CFA4 nem terjeszt modellt; a felhasználó tölti le az általa választottakat (SETTLED 2026-11-07) | A katalógus tartalmazhat sok modellt, de a gépen csak a felhasználó által letöltöttek vannak; a verseny a telepített néhányra korlátozódik |
| K6 | **ONNX Runtime** mint általános inferencia-réteg, TensorRT-vel | Az ADR 0008: az első kör egyetlen futtatója az ONNX Runtime, de **nem kötelező** (István 2026-11-01); futtatót képességenként választunk | Összhangban; a dokumentum nem ellentmond, csak szűkebb |

### 3.2 Átvett új javaslatok, amelyeket érdemes átvenni

| # | Javaslat | Miért érdemes | Hova illik |
|---|---|---|---|
| N1 | **Időbeli konzisztencia mint külön követelmény** (6. réteg): arccsere, háttércsere állóképen jó, mozgásban villog | Az ADR-ben nincs külön elem; a 200 típusból legalább a 38, 71–80, 91–100, 101–110, 137–139 érinti | Elfogadási kritérium és mérőszám minden M1, M2, M4, M6 képességnek (7.4) |
| N2 | **Három üzemmód:** interaktív előnézet, háttérfeldolgozás, végleges minőségű render, ugyanazzal a modellel, eltérő erőforrás- és minőségi beállítással | Az ADR-ben az Előnézet és az Alkalmazás szerepel, de nincs jobosztály és prioritás | `cfa4-tasks` jobosztály (preview > background > final), a manifest `run` paraméterei (7.4) |
| N3 | **Generatív renderben a modell, a mag (seed) és az összes paraméter rögzítése** | Reprodukálhatóság; a végleges exporthoz kell | `run` paraméter és az asset-metaadat. **Ellenőrizendő** a CFA4-sdk sémájában, megvan-e már |
| N4 | **Hardvertudatos modellválasztás** a minőségi elvárás alapján | Az ADR-ben a Registry már hardver szerint szűr | Elfogadva; a minőségi elvárás a kártya VRAM-szintjéhez kötődik |
| N5 | **Csempézés és időbeli szegmensek** nagy felbontásnál | A 2K-s ígérethez kell 12 GB-on | ACS végrehajtási terv, képesség-szintű `tiling` mező |

---

## 4. A Python 3.14-es szempont

A feltöltött lista logikája: Rust-elsőbbség, Python 3.14 csak tartalék, mert az Ubuntu 26.04 rendszer-Pythonja 3.14. A CFA4 tervében ez **nem szűrő**:

- A workerek nem a rendszer Pythonját használják, hanem a `uv` által rögzített interpretert, egyetlen közös PyTorch-környezetben, egy CUDA-családdal (a CUDA 13.x is elfogadott, István 2026-11-27; a CUDA 12.x-re és 13.x-re épülő projektek a környezet kiválasztásakor egyenként mérlegelendők, a cél továbbra is egyetlen közös verzió) (ADR 0008 6. pont). Egy repó „Python 3.14 nem igazolt” státusza ezért nem zárja ki.
- Az igazi kérdés: **melyik Python-verziót kéri a repó, és belefér-e a közös környezetbe.** A 29 „eltérő dokumentált környezet” hely (CTRVIDEO, DYNINTER, HALLO, STEREO, SHADOW) ilyen jelölt: külön környezetet csak írásos indoklással kaphatnak.
- **Javaslat:** a „Python 3.14” oszlop helyett `python_requires` és `cuda_requires` mező kerüljön a jelöltekhez (a repó leírásából, ellenőrizve), és a Registry ezt hasonlítja a közös környezethez.

---

## 5. A Rust–YouTube kutatás

**Kiindulás:** 80 projekt, 9 kategória. Futtatási teszt nincs, licencvizsgálat nincs. A kutatás maga is ezt írja.

### 5.1 Ütközés a CFA4 külső forrás tervével

A `CFA4-VIDEO-EXTERNAL-SOURCES-001` 1.3. és V-9 pontja: **YouTube-letöltés nincs**, mert az ÁSZF tiltja az automatizált hozzáférést; AC-8 szerint sincs YouTube-letöltési leíró. Ezért a kutatás letöltő-ága (1., 5. kategória: Open Video Downloader, ytdlp-gui, rusty_ytdl, yt-dlp-wrapperek, 31 projekt) **nem vehető át**. Ugyanez igaz a nem hivatalos InnerTube-ra épülő keresőkre és feliratlekérőkre (RustyPipe, youtubei-rs, yt-transcript-rs, 8. kategória), mert az nem a hivatalos API.

### 5.2 Amit át lehet venni

| Terület | Projekt | Megjegyzés | Ki dönt |
|---|---|---|---|
| **Feltöltés a hivatalos API-n** | youtube-video-uploader, google-youtube3 | OAuth2, megszakítás utáni folytatás. A `google-apis-rs` karbantartási módban van, ezért inkább saját, vékony kliens ajánlott. Licenc ellenőrizendő | Nem AI-terv: a `marketing-tools.md` / `social.rs` tulajdonosa |
| **Felirat-megjelenítés** | subrandr (SRV3) | Ötletforrás, licenc ellenőrizendő | Felirat- és `captions` terv |
| **Szinkronpipeline-ötlet** | vdub (ASR + fordítás + TTS) | Csak a módszer. A CFA4-ben ezt már a `cfa4-speech`, a MADLAD-400 és a `cfa4-tts` adja; a **hangklónozás hozzájárulás-nyilatkozatot** kér | AI F5 és később |
| **MCP-ötlet** | ironbeard-mcp-youtube, rust-whisper-mcp | A CFA4-nek már van MCP-je ("minden parancs") | Nincs teendő |
| **Kizárva** | ytswarm, YouTubeTLDR, youtube-to-polished-transcript | Külső ASR/LLM-szolgáltatót igényelnek; a CFA4 helyi-első | Nem kerül be |

### 5.3 Következtetés

A YouTube-kutatás az AI-tervbe **egyetlen sorban** kerül: „a feltöltő és a felirat a nem AI terveké; az AI-réteg nem hív YouTube-ot”. Javaslom, hogy a feltöltési részt külön, a `marketing-tools.md` tulajdonosa vegye fel.

---

## 6. Az öt hangminta

### 6.1 Mit mértem (és mit nem)

Az ffmpeg `ebur128`, `silencedetect`, `astats` és `aphasemeter` szűrőit futtattam. **Hallgatni nem tudtam, beszédfelismerést és VAD-ot nem futtattam** (nincs modell a környezetben); a tartalmat a fájlnevek alapján írom, és jelölöm, ahol csak a névből következik.

| Fájl (röviden) | Hossz | Formátum | Hangosság (I) | Csúcs (true peak) | Sztereó-korreláció | Megfigyelés |
|---|---:|---|---:|---:|---:|---|
| `swamp-izzo-voice-tag-end-of-the-world` | 5,33 s | 44,1 kHz, 16 bit, sztereó | −12,6 LUFS | 0,0 dBFS | 0,60 | Hangtag; a hang 4,83 s-nál elhal, 0,46 s csend a végén |
| `emotial-spoken-voice-the-end-of-the-world` | 48,44 s | 44,1 kHz, 16 bit, sztereó | −13,1 LUFS | −0,5 dBFS | 0,44 | Hosszú, dinamikus (LRA 12,7 LU); a leghosszabb fájl |
| `male-determination-spoken-vox-voice_G_major` | 1,04 s | 44,1 kHz, 16 bit, sztereó | −11,6 LUFS | 0,0 dBFS | 0,90 | Nagyon rövid; az első 0,3 s csend; a névben „G major” |
| `i-am-the-bass-spoken-demon-voice_150bpm` | 1,61 s | **48 kHz**, 16 bit, sztereó | −14,6 LUFS | 0,0 dBFS, **lapos csúcs (flat factor 22)** | 0,85 | **Túlvezérelt (vágott) hullámforma**; az 1,29 s után csend; a névben „150 bpm” |
| `cinematic-horror-vocals-i-saw-the-end-of-the-world` | 15,23 s | 44,1 kHz, 16 bit, sztereó | −14,4 LUFS | −1,0 dBFS | **0,27** | Széles sztereó (effektes); dinamikus (LRA 11,9 LU) |

Közös jellemzők: mind erősen feldolgozott, hangos (−11,6…−14,6 LUFS, jóval a −23 LUFS cél felett) és sztereó; három fájl elején vagy végén mérhető csend van (swamp, male, demon). **Ezek nem természetes, zajos felvételek.** Zajszűrés- vagy zajos-VAD tesztre nem alkalmasak; arra szintetikus zajjal kevert változat kell (lásd HT-6).

### 6.2 Mire használom őket (tesztterv)

Minden teszt **opcionális fixture**: a `CFA4_SPEECH_FIXTURE`-hez hasonlóan környezeti változóból olvassa a fájlt, és ha nincs ott, kihagyja magát. A tesztek nem kerülnek a repóba bináris adattal.

| Teszt | Fájl(ok) | Mit vizsgál | Elvárás (tervezet) | Kapu |
|---|---|---|---|---|
| **HT-1 Beszéd–csend határ (VAD)** | mind az öt | A V1-B Silero-detektor a beszéd elejét és végét jól adja-e feldolgozott hangon | A szigorú ±32 ms **csak emberi referenciacímkével** értelmezhető; feldolgozott hangra `silencedetect` szerinti ±100 ms tágított küszöb; a 1,04 s-os fájlon nem dobhat hibát | V1-B nyitott pontja (CFA4 #1762) |
| **HT-2 Hangosság (R128)** | mind | `audio-dsp` R128-mérés egyezik-e az ffmpeg `ebur128`-cal | ≤ 0,1 LU eltérés a 6.1-es értékektől | meglévő kód, nincs kapu |
| **HT-3 Túlvezérlés-észlelés** | `…demon-voice_150bpm` (vágott), `…swamp-izzo…` (0 dBFS) | Új „clipping/true-peak” észlelés, tiszta jelet nem jelez | A demon-fájlt jelzi (lapos csúcs), a −1,0 dBFS horror-fájlt nem | `audio-dsp`, nincs AI |
| **HT-4 Sztereó–mono kompatibilitás** | `…horror-vocals…` (0,27), `…emotial…` (0,44) | Mono-összegzés után mekkora a veszteség; a mastering ne rontsa | Figyelmeztetés 0,5 alatti korrelációra | `audio-dsp` |
| **HT-5 Ütem és hangnem** | `…150bpm`, `…G_major` | `remix.rs` BPM- és kroma-becslés a névben szereplő értékkel | **Csak irányadó:** a név nem referencia; 1–1,6 s hosszon a BPM-becslés nem megbízható, ezért a teszt a *hibatűrést* (nem összeomlik, bizonytalanságot jelez) ellenőrzi, nem az értéket | `remix.rs`, M12 |
| **HT-6 Zajos VAD / ASR-robusztusság** | a tiszta fájlok + szintetikus zaj | A VAD és a Whisper-előszűrő zajos változaton | Tesztben generált zaj (nincs bináris adat), SNR 20/10/0 dB; ±32 ms nem követelmény | V1-B, F5 |
| **HT-7 Kényszerített igazítás (F3)** | `…emotial…` (48 s), `…swamp-izzo…`, `…horror…` | **Csak ha** István megadja a szöveget (a három fájl mindegyike az „end of the world” frázist viszi, de a szöveget nem hallottam); az F3 küszöbei a modellválasztás 4. pontja szerint | Referenciaszöveg és kézi címke nélkül **nem futtatható**; a horror és a swamp effektes ének/dörmögés, a wav2vec2-base-960h-t várhatóan rontja | AI-F3 |
| **HT-8 Hangklónozás / konverzió: hozzájárulás-kapu** | `…demon-voice…`, `…horror…` (hangeffekt) | A klónozó funkció a hozzájárulás-nyilatkozatot kéri, és az exportban az „AI által módosított” jelölés ott van | Funkcióteszt, a hangminta csak bemenet; **ne töltsünk klónozó modellt ezekre a hangokra, amíg a jogtulajdonos nem ismert** | F5, később |

### 6.3 Jog és kezelés

- **Felhasználási feltétel (István, 2026-11-27):** a hangmintákat **szabadon lehet használni, de csak tesztelésre**. A licenc-kérdés ezzel lezárt, nem nyitott pont.
- **Engedélyezett:** helyi tesztfájlként használni (mérés, VAD-, hangosság-, ütem-, igazítási tesztek), a `/mnt/project-files/uploads/hearth/` alatt, és csak a fenti környezeti változón át elérni.
- **Kizárt, hacsak István külön nem engedi:** a repóba tenni (a CLAUDE.md szerint média nem kerül a repóba, és nincs `.attribution` sem), terjeszteni vagy csomagolni, modell tanítására vagy finomhangolására használni, hangklónozás alapjául venni (HT-8 csak a hozzájárulás-kapu működését nézi, klónozó modellt nem töltünk rájuk), valamint a CFA4 bemutató- vagy marketinganyagában felhasználni.
- A tesztfuttatás az eddigi szabály szerint megy: `run-minspec.sh`, korlátozott cgroup/`prlimit`, egyetlen referencia-GPU.
- A referenciacímkék (`.speech.tsv`) elkészítésére két út van: István címkéz kézzel, vagy a Silero + `silencedetect` kimenetét István átnézi. Hallgatás nélkül **én nem írok „referencia” címkét**; a 6.1-es csendhatárok mérési értékek, nem emberi referenciák.

---

### 6.4 Kiegészítő felmérés (energiaküszöbös, modell nélkül)

Egy második, 50 ms-os energiaküszöbös ellenőrzés (nem Silero VAD, nem felirat-időzítés) szerint az aktív keretek aránya 80–95%, az energiaszegmensek száma: 48 s-os minta 62, a horror 4, a többi 1–1. Következtetések:
- Mind sztereó, 44,1 vagy 48 kHz, a Silero VAD és a wav2vec2 viszont 16 kHz mono bemenetet vár: a mintavétel-átalakítás és a sztereó→mono lépés tesztelhető rajtuk, a 48 kHz-es minta a nem egész arányú átalakítást is kipróbálja (új teszt **HT-9**).
- Az egyszerű küszöb csak 4–5% csendet talál: zenés, utózengéses, effektezett hangnál ez várható, ezért ezek **nehéz VAD-esetek**, a V1-B egyik valódi mércéje; a 48 s-os érzelmes beszéd (sok szünet) a fő eset, a hosszú effektes minták a hamis pozitív arányt mérik.
- A tényleges Silero- és wav2vec2-futtatás a modellkezelő és a modell letöltése nélkül nem indítható; ezt nem futtattam.

## 7. Az új terv

A terv **az ADR 0008 kapuit (AI-F0…AI-F6) nem cseréli le, hanem kiegészíti.** Nem új kapu és nem új funkció indul: adatot és elfogadási kritériumot tisztázunk.

### 7.1 Alapelvek (változatlanok, nem kérdezzük újra)

CFA4-nek nincs kereskedelmi verziója · a CFA4 nem terjeszt modellt, a felhasználó tölti le, egyszeri elfogadással · nincs saját modell az AI-rétegben (a saját tanítású modell csak az alkalmazáson belül, külön terv: CFA4-AI-MODEL-TRAINING-001) · minimum RTX 3060 12 GB, 16 GB RAM, nincs 8 GB-os profil · nincs csendes tartalék · helyi-első · „CFA4” név.

### 7.2 200 típus → 32 képesség → kapuk

**Alapelv.** A felhasználó felé a 200 típus keresési és menücímke marad (értékes szókincs), de a motorban csak a képesség létezik; a típus a képesség egy előbeállítása (kondíció, sablon, stílus). Ez már a meglévő besorolás szerkezete; az új terv kötelező elvvé teszi, és minden kapu kilépési feltétele **képességre**, nem típusra szól.

**Besorolás a CSV szerint:**

| Besorolás | Darab | Megjegyzés |
|---|---:|---|
| Képesség | 32 | Önálló funkció |
| Változat | 124 | Egy másik képesség beállítása vagy kondíciója |
| Sablon | 21 | Nem modell: M7/M8 sablon vagy pipeline |
| Kísérleti | 13 | Nincs érett jelölt, nem kapuköteles |
| Architektúra | 5 | Alapréteg-kérdés, nem funkció |
| Üzemmód | 2 | 191, 192 |
| Kihagyás, szabályzat kell | 3 | 181 (orvosi), 190 (megfigyelési szintetikus videó) és egy szabályzatfüggő sor |

**Képességcsaládok és kapuk** (a CSV „Futtatás” és „Kapu” oszlopára építve; a darabszámok közelítések):

| Család | Típusszám | Futtató | Kapu | Megjegyzés |
|---|---:|---|---|---|
| Nem AI (hagyományos algoritmus, Rust, M12 + `audio-dsp`) | 27 | Rust | folyamatos, F0 után | stabilizálás, zoom/pan, rolling shutter, grain, hurok: modell nélkül; az **első** látható eredmények |
| M5/M4 képjavítás, interpoláció | kb. 25 | ONNX | AI-F4 | zajszűrés, képkocka-interpoláció, felskálázás (#91, a felhasználó tölti le a modellt) |
| M10 átirat és illesztés | 5 | candle, ONNX | AI-F3 (angol), F4 (magyar), F5 (átirat) | a letöltött felirat (5. pont) legfeljebb bemenet |
| M6 SAM2, matting, rotoszkóp | 3 | ONNX + PyTorch | AI-F4 | a 71–80 (inpainting, csere) maszkbemenete |
| M13–M15 hang (60 funkció) | 60 | candle, PyTorch | AI-F5/F6 | változatlan, lásd `hang-besorolas.csv` |
| M1 (64), M2 (13), M3 (7), M9 (13), M11 (11), M7 (18) | 126 | PyTorch | **AI-F6** | a felhasználó tölti le a modellt; 12 GB-on feltételes; nincs automatikus CPU-út |
| M8 LLM-vezérelt gyártás | 28 | helyi LLM + a többi | AI-F6 | sablonok; a vezérlés az LLM, a képi rész M1 |
| Kísérleti | 13 + 11 | – | AI-F6 után | nincs vállalás |

**A 36 jelölt nélküli típus** (2.1) három irányba oldható: (a) **ComfyUI-n át elérhetők** (E1; ide tartozik a 7, 18–20, 74–79, 88–90 és még több), (b) **hagyományos Rust-algoritmust igénylők** (115, 116, 117, 131–136), (c) **sablonok** (168, 169, 182, 185); a 181 külön döntés. A pontos besorolást a kísérő CSV oszlopai adják.

**Kész-definíció (képességre).** Egy képesség akkor kész, ha: (1) van manifest-leírója négyrészes licenccel és rögzített súly-hash-sel (nem terjesztett); (2) a `run-minspec.sh` alatt (RTX 3060 12 GB, 16 GB RAM, cgroup) lefut, CI-naplóval; (3) a kimenet az idővonalon `MediaSource`, Undo/Redo-val és projektverzió-ellenőrzéssel; (4) videókimenetnél az időbeli konzisztencia-mérés (S2) lefut és tárolódik; (5) a leíró felsorolja, mely típusokat fedi a 200-ból. **Követendő mutató:** „hány típus érhető el legalább egy mért képességgel” (ma 0), nem a 200 darab.

**Három belső lépés, nem új kapu** (az ADR 0008 kapuin belül):
- **S1 – Képesség-leírók a 200-ból.** A 32 képességnek egy-egy manifest és a típus-előbeállítások listája; a 200 típus kereshető a Qt 6 felületen, a motor a 32 képességet ismeri (AI-F1).
- **S2 – Időbeli konzisztencia mint kötelező ellenőrzés** (3.2 N1): képkockák közötti villogás-, szín- és maszkremegés-mérés egyszerű Rust-metrikával, a job eredményének része; a `cfa4-ai-jobs` minőségellenőrző lépése (AI-F4-től minden videós képességre).
- **S3 – Három feldolgozási mód** (3.2 N2): előnézet / háttér / végleges mint jobosztály és minőségi profil, nem külön rendszer (AI-F2 jobtár, AI-F4 első használat).

**Elmarad vagy halasztódik:** 181 és 190 kihagyás; 38 (arccsere) csak a döntött szabály szerint (projektenkénti hozzájárulás-nyilatkozat, nem kikapcsolható „AI által módosított” jelölés); a lista 60+ ComfyUI-helye **nem** jelent ennyi külön integrációt; saját modell nincs az AI-rétegben.

### 7.3 Adatmodell és licenc

1. **Egyetlen forrás:** a 200 típus és az 5-5 jelölt egy táblába kerül (`200-tipus-besorolas.csv` + a kísérő összevetés), a „P-kódok (eredeti lista)” oszlop, amelynek „feloldása még hiányzik”, **elhagyható**, mert a feltöltött lista a repókat közvetlenül adja.
2. **Jelölt-mezők:** `python_requires`, `cuda_requires`, négyrészes licenc (kód, függőség, súly, tanítóadat), `license_verified` (igen/nem), `verified_date`. A licenc „emlékezetből” jelölése megszűnik, ha ellenőrzés történt.
3. **Licenc-kapu:** egy jelölt csak akkor lép „Elsődleges”-be, ha a `code` és a `dependencies` rész ellenőrzött. A `weights` és a `dataset` a felhasználó felelőssége (SETTLED), nem blokkol.
4. A **GS → gsplat** csere és a COMFY/COMFY314 átsorolás (E1, E4) a 8. pont döntései után kerül a táblába.

### 7.4 Új elfogadási kritériumok (a hibrid dokumentumból, N1–N3, N5)

- **Időbeli konzisztencia (minden M1, M2, M4, M6 képesség):** a kimenetre villogás-, színeltolódás- és maszkremegés-mérés. Küszöbértékeket a kapunál, a referenciakártyán mért adatból javaslok; most **nem** írok ki számot, mert nincs alapja.
- **Jobosztályok:** `preview` > `background` > `final`; az előnézet nem szoríthatja ki a végleges rendert, és fordítva sem éheztethető.
- **Reprodukálhatóság:** végleges generatív renderben a modell revízió, a seed és a paraméterek az asset metaadatába kerülnek; ellenőrzendő az SDK sémája (3.2, N3).
- **Nem destruktív:** az AI-eredmény új, verziózott asset (kép, videó, maszk, réteg); az eredeti sosem módosul.

### 7.5 Ütemezés

Semmi nem indul előbb, mint az ADR 0008 F0-ja (Qt6 kész, egui kikerült), kivéve amit István már egyedi engedéllyel előrehozott (modellkezelő AI-F1, V1-B Silero, GUI-független részek). A terv által érintett teendők:

| Teendő | Mikor | Mi kell hozzá |
|---|---|---|
| T1 Dokumentum-szintű: a CSV-k frissítése (E1, E4, 7.3) | Jóváhagyás után azonnal; nem kód | István jóváhagyása a 8. pont szerint (D1–D9) |
| T2 Hangminta-tesztek HT-2, HT-3, HT-4 (nem AI, `audio-dsp`) | Az F0-tól független, mert nem AI és nem GUI | Külön indítási engedély |
| T3 HT-1, HT-6 (V1-B) | A V1-B nyitott pontjaival együtt | István engedélye a V1-B folytatására |
| T4 HT-7 (F3) | AI-F3 | Referenciaszöveg Istvántól |
| T5 Licencvizsgálat az Elsődleges jelöltekre (12 db) | Kapu előtt, kapunként | Hálózat; az AI-kapu szerint |
| T6 Időbeli konzisztencia és jobosztályok az SDK-ban | AI-F2 | SDK-PR, a Gazda-sorrenddel |

---

### 7.6 Kiválasztott projekt képességenként (István, 2026-11-27)

A lista öt helye csak jelölt volt; a terv minden típushoz **egy kiválasztott projektet** és egy tartalékot nevez meg. A teljes, 200 soros választás a kísérő CSV új oszlopaiban van (`Kiválasztott projekt`, `Kiválasztott repó`, `Erősség`, `Indok`; az összeállítás a 7.6 pont 5. szabálya szerint); itt a 32 önálló képesség.

**Kiválasztási szabály** (a `projektjeloltek.csv` „Javaslat” és megjegyzés oszlopából, tehát nem mérésből):
1. A típus öt helye közül az nyer, amelyik a legjobb javaslatot kapta: Elsődleges, majd Tartalék, majd Rust-jelölt, majd Referencia. A **ComfyUI** (COMFY, COMFY314) nem versenyez, mert az a futtató, nem modell; a GS helyett gsplat jön.
2. A típus motorcsaládjával egyező projekt előnyt kap egy másik családba tartozó, jobb javaslatú projekttel szemben (például hangvezérelt típusra az M2-es HALLO2, nem a WAN22).
3. A Rust-jelölt (BRAIN, MOLD, REEL, VIDGEN stb.) csak akkor nyer, ha nincs jobb; ilyenkor az erősség „alacsony”, mert a lista szerint AI-funkciójuk nem igazolt. A CV (candle-video) kivétel: a CFA4 is candle-t használ.
4. Ahol a CSV futtatója nem neurális (CFA4 renderer, Rust-algoritmus, `audio-dsp`), a választás „nem modell”; ahol az M8 pipeline (helyi LLM), ott „saját pipeline”.
5. **Összeállítás (István, 2026-11-27: elfogadható, ha egy típushoz 2 vagy több projektből kell megoldást összeállítani).** Ahol a választás „gyenge” vagy „alacsony”, a kísérő CSV `Összeállítás (2+ projekt)` oszlopa a motorcsalád alapprojektjét (M1: WAN22, M2: HALLO2, M3: MIMIC, M4: DENO, M5: PRRIFE, M6: SAM 2 + DIFFUER, M9: NERF, M11: COSMOS) és a típushoz választott projektet együtt nevezi meg: az alapprojekt adja a generáló vagy javító magot, a másik a típus-specifikus kondíciót vagy módszert. **Ez tervezői javaslat: az összeállítás működését nem próbáltam ki,** kapu előtt mérni kell.
6. Két helyen a **terv már döntött**, és az felülír: a #91/#92 felskálázás Real-ESRGAN, a #76, #137, #138 maszkolás SAM 2. Ezek nincsenek az öt hely között; jelölve.

**Eredmény a 200 típusra:** erős 53, közepes 74, gyenge 28, alacsony 9, nem modell 36, nincs jelölt 0. A „gyenge” és „alacsony” sorok a 2.1 pont jelölt nélküli típusai; ezeknél a választás ideiglenes, és 37 típusnál összeállítás (2+ projekt) készült.

| # | Képesség | Család | Kiválasztott | Repó | Erősség | Indok |
|---:|---|---|---|---|---|---|
| 1 | Text-to-Video (T2V) | M1 | **WAN** | wan-video/wan2.1 | erős | Elsődleges jelölt a motorcsaládban: Apache-2.0; 1.3B 12 GB-on is fut; a VACE-ág a 71–80-hoz |
| 2 | Image-to-Video (I2V) | M1 | **WAN** | wan-video/wan2.1 | erős | Elsődleges jelölt a motorcsaládban: Apache-2.0; 1.3B 12 GB-on is fut; a VACE-ág a 71–80-hoz |
| 3 | Video-to-Video (V2V) | M1 | **MOLD** | utensils/mold | alacsony | Rust; a lista szerint AI-funkciója nem igazolt, érettség ellenőrizendő |
| 5 | Speech-to-Video | M2 | **HALLO2** | fudan-generative-vision/hallo2 | közepes | Tartalék jelölt: hosszú talking head |
| 8 | Storyboard-to-Video | M8 | **Saját pipeline** | — | közepes | CFA4 saját M8 pipeline: helyi LLM + a kiválasztott M1/M2 képesség; minta: OPENM, PIXELLE |
| 9 | Script-to-Video | M8 | **Saját pipeline** | — | közepes | CFA4 saját M8 pipeline: helyi LLM + a kiválasztott M1/M2 képesség; minta: OPENM, PIXELLE |
| 22 | Motion-Transfer | M3 | **MIMIC** | tencentarc/mimicmotion | erős | Elsődleges jelölt a motorcsaládban: pózvezérelt emberi videó |
| 24 | Human-Motion Generation | M3 | **MIMIC** | tencentarc/mimicmotion | erős | Elsődleges jelölt a motorcsaládban: pózvezérelt emberi videó |
| 31 | Talking-Head Generation | M2 | **LIVE** | kwaivgi/liveportrait | közepes | Tartalék jelölt: LivePortrait, gyors reenactment; a használt arcdetektor-modellek licence ellenőrizendő |
| 34 | Lip-Sync Generation | M2 | **LAT** | bytedance/latentsync | erős | Elsődleges jelölt a motorcsaládban: LatentSync, lip-sync |
| 42 | Multi-Shot Video Generation | M8 | **Saját pipeline** | — | közepes | CFA4 saját M8 pipeline: helyi LLM + a kiválasztott M1/M2 képesség; minta: OPENM, PIXELLE |
| 47 | Camera-Controlled Generation | M1 | **WAN22** | wan-video/wan2.2 | erős | Elsődleges jelölt a motorcsaládban: Apache-2.0; TI2V-5B és A14B, 12 GB-on offloaddal/kvantálva |
| 51 | 2D Animation Generation | M7 | **CFA4 renderer** | — | nem modell | A CFA4 saját Rust renderere adja, neurális modell nélkül; a Rust-jelöltek csak referencia |
| 58 | Motion-Graphics Generation | M7 | **CFA4 renderer** | — | nem modell | A CFA4 saját Rust renderere adja, neurális modell nélkül; a Rust-jelöltek csak referencia |
| 61 | Text-to-3D-to-Video | M9 | **NERF** | nerfstudio-project/nerfstudio | erős | Elsődleges jelölt a motorcsaládban: nerfstudio; Apache-2.0 |
| 65 | Gaussian-Splatting Video | M9 | **GSPLAT** | nerfstudio-project/gsplat | közepes | gsplat az Inria GS helyett (ADR 0008 8. pont); a repó-azonosító ellenőrizendő |
| 71 | Video Inpainting | M1 | **DIFFUER** | lixiaowen-xw/diffueraser | erős | Elsődleges jelölt a motorcsaládban: diffúziós objektumeltávolítás |
| 76 | Background Replacement | M6 | **SAM 2** | facebookresearch/sam2 | közepes | A terv szerinti SAM 2 (AI-F4, K4); nem az 5 hely között; licence ellenőrizendő |
| 78 | Semantic Video Editing | M1 | **VIDTOKEN** | tokenflow-vid/tokenflow | gyenge | Csak referencia-jelölt: régi szerkesztési módszer; nincs jobb a típus helyei között |
| 81 | Video Style Transfer | M1 | **RAVE** | rehg-lab/rave | gyenge | Csak referencia-jelölt: régi szerkesztési módszer; nincs jobb a típus helyei között |
| 91 | Video Super-Resolution | M4 | **REALER** | xinntao/real-esrgan | erős | Az F3/#91 döntés szerint (ADR 0008, modellvalasztas-091); nem az 5 hely között, a felhasználó tölti le |
| 93 | Video Denoising | M4 | **FASTDVD** | m-tassano/fastdvdnet | közepes | Tartalék jelölt: gyors videózajszűrés, ONNX-képes |
| 101 | Frame Interpolation | M5 | **PRRIFE** | hankhank10/practical-rife | erős | Elsődleges jelölt a motorcsaládban: Practical-RIFE, ONNX-képes |
| 108 | Temporal Consistency Refinement | M5 | **VSR** | ckkelvinchan/basicvsr_plusplus | közepes | Tartalék jelölt: BasicVSR++; ONNX-export ellenőrizendő |
| 113 | Film Grain Reconstruction | M12 | **Rust-algoritmus** | — | nem modell | Hagyományos algoritmus a CFA4-ben (M12), modell nélkül |
| 114 | Colorization | M4 | **DEOLD** | jantic/deoldify | közepes | Tartalék jelölt: DeOldify színezés |
| 115 | Video Stabilization | M12 | **Rust-algoritmus** | — | nem modell | Hagyományos algoritmus a CFA4-ben (M12), modell nélkül |
| 116 | Rolling-Shutter Correction | M12 | **Rust-algoritmus** | — | nem modell | Hagyományos algoritmus a CFA4-ben (M12), modell nélkül |
| 124 | Music-Synchronized Animation | M10 | **audio-dsp + M1/M7** | — | nem modell | Hangelemzés az audio-dsp-vel, a képet a kiválasztott M1/M7 képesség adja |
| 137 | AI Rotoscoping | M6 | **SAM 2** | facebookresearch/sam2 | közepes | A terv szerinti SAM 2 (AI-F4, K4); nem az 5 hely között; licence ellenőrizendő |
| 151 | Prompt-to-Film | M8 | **Saját pipeline** | — | közepes | CFA4 saját M8 pipeline: helyi LLM + a kiválasztott M1/M2 képesség; minta: OPENM, PIXELLE |
| 173 | Zoom and Pan Generation | M12 | **Rust-algoritmus** | — | nem modell | Hagyományos algoritmus a CFA4-ben (M12), modell nélkül |

**Korlátok:** a választás a CSV javaslatán és megjegyzésén alapul; a projektek licencét és követelményeit a 7.8 pont élő ellenőrzése adja, **működésüket nem futtattam**. A „közepes” és „gyenge” sorok felülvizsgálatát a kapu előtt, mért adattal javaslom.

---

### 7.8 Élő ellenőrzés (2026-11-27)

István szabálya szerint nem emlékezetből dolgozunk. A 47 érintett repót (32 kiválasztott, 13 donor-jelölt, SAM 2, gsplat) a GitHub-oldalukról ellenőriztem; a teljes táblázat forrás-linkkel és dátummal: [`cfa4-ai-200-ellenorzes.csv`](cfa4-ai-200-ellenorzes.csv).

**Állapot (frissítve):** a licencet és a követelményeket mind a 47 repónál sikerült ellenőrizni, ebből 4 csak részben (ECHO2, MOTIONCTRL, REEL, MDV). **Négy hivatkozás a feltöltött listában rossz volt** (a projekt máshol él): MimicMotion (Tencent/MimicMotion, nem TencentARC), Practical-RIFE (hzwer, nem hankhank10), TokenFlow (omerbt, nem TokenFlow-Vid), Pixelle-Video (AIDC-AI, nem AiuniAI); a LivePortrait pedig átkerült a KlingAIResearch alá. Ezeket a CSV-ben kijavítottam. Mind a négy javított projekt licence rendben (Apache-2.0, MIT, MIT, Apache-2.0). Az MDV licence MIT, a README nem látható.

**Utolsó commit dátuma 43 repónál ismert** (HTML commit-oldalról, szünetekkel, ismételve), **4 repónál nem sikerült** (Wan2.2 és vidgen: sebességkorlát; ttv-pipeline: tartós hiba; Pixelle-Video: az oldal másik néven, ATH-MaaS alatt szolgált, ezért nem igazolt). **Karbantartatlannak látszik** (2022–2024 utolsó commit): RVRT (2022-10), videocomposer (2023-11), BasicVSR_PlusPlus (2023-02), M3DDM-Video-Outpainting (2024-01), FASTDVD (2024-02), Real-ESRGAN (2024-04; a #91 felskálázás kiválasztottja, ezért a stabil BSD-3 licenc mellett a karbantartás felülvizsgálandó), DYNINTER (2024-09), 4DGaussians (2024-10), sam2 (2024-12), DEOLD (archivált, 2024-10). Az aktív projektek (2026): mold, Practical-RIFE, InfiniteTalk, LivePortrait, Cosmos, gsplat, candle-video, sjkim1127/rust-motion és több más.

**Javítás: a nem kereskedelmi licenc nem kizáró ok.** A CFA4 nem kereskedelmi és ingyenes, önkéntes adománnyal támogatható (nem nyit meg semmit). Az NC-licenc ezért önmagában nem zárja ki a projektet; a GPL-3.0-kompatibilitás és a modell-szabályok viszont maradnak: a kód nem kerül a GPL-es magba, hanem **külön folyamatú, a felhasználó által letöltött worker** lehet, a felület a letöltéskor megmutatja a feltételeket, és egyszeri elfogadást kér; új NC-kódot az ADR 0008 8. pontja szerint egyenként a tulajdonos hagy jóvá (D12).

**Ami a licencellenőrzésből kiderült:**

| Megállapítás | Projektek |
|---|---|
| NC vagy korlátozott kód/súly (worker, D12) | SONIC (CC-BY-NC-SA-4.0), RVRT (CC-BY-NC-4.0), STEREO (Tencent: csak kutatás/oktatás), VIDCOMP (a súly csak kutatás/NC), DIFFUER (a ProPainter S-Lab licencét kell betartani), LIVE és MOLD (az InsightFace-modellek csak NC kutatás) |
| Archivált vagy 2022–2024 óta nincs commit | DEOLD (archiválva 2024-10-19), RVRT (2022), videocomposer (2023), BasicVSR_PlusPlus (2023), M3DDM (2024-01), FASTDVD (2024-02), Real-ESRGAN (2024-04), DYNINTER, 4DGaussians, sam2 (2024) |
| Régi környezet (CUDA 11.x), nem fér a közös CUDA 12.x/13.x környezetbe (külön környezet írásos indoklással, vagy csere) | FOURD (Python 3.7, CUDA 11.6), OUT (CUDA 11.7), RAVE (Python 3.8, CUDA 11.8), RVRT (CUDA 11.1), STEREO (Python 3.8, CUDA 11.8), VIDCOMP (CUDA 11.3), NERF (CUDA 11.8), HALLO2 (CUDA 11.8) |
| CUDA 13.x elfogadva (István, 2026-11-27): ez már nem ütközés | COSMOS (CUDA 13 ajánlott, 12.8 is megy): a CUDA-ütközés megszűnt, a licenc (OpenMDW-1.1) vizsgálata marad |
| 12 GB-on korlát | LAT: az 1.6 verzió 18 GB VRAM-ot kér, 12 GB-on az 1.5 marad |
| Tiszta, GPL-kompatibilis és illik a CUDA 12.x-hez | WAN, WAN22 (Apache-2.0), FRAMEPACK (CUDA 12.6), INFINITE, SAM 2, gsplat, CV (CUDA 12.x), REALER (BSD-3) |
| Donor: használható kód | RUSTMOTION (Apache-2.0 vagy MIT), MERC, NFRAME, VCR, VIDGEN, MANIM (MIT) |
| Donor: kód NEM vehető át | **ONDA** (FSL-1.1: nem GPL-kompatibilis; ötletforrás), **OPENM** (AGPL-3.0: tiltott) |
| Donor: nem hasznos | MONEY, SHORT (külső API-kra épülnek, a CFA4 helyi-első) |

**Következmény a kiválasztásra:** a DEOLD (#114 színezés) és a régi környezetű projektek (FOURD, OUT, RAVE, RVRT, VIDCOMP) választása felülvizsgálandó; az erről szóló döntés a D12.

### 7.7 Kizárt projektek (nem kellenek)

A 107 jelöltből **32 marad** (a kiválasztottak és az összeállítások projektjei, plusz a SAM 2 és a gsplat a listán kívülről), **30 kizárva, 45 Referencia (nem kizárt, mérési alap)**. **A kizárás véglegesítve (D11, István 2026-11-27):** a 7.6 pont szabálya és a régi, élő forrásból nem újraellenőrzött CSV-javaslat alapján készült; a nem kereskedelmi licenc önmagában nem ok a kizárásra. A kizárt projekteket nem hasonlítjuk tovább, nem mérjük és nem vizsgáljuk a licencüket; új döntéssel visszahozhatók.

**Marad (32):** COSMOS, DENO, DEOLD, DIFFUER, DYNINTER, ECHO2, FASTDVD, FOURD, FRAMEPACK, HALLO2, INFINITE, LAT, LIVE, MDV, MIMIC, MOLD, MOTIONCTRL, NERF, OUT, PRRIFE, RAVE, REALER, REEL, RVRT, SONIC, STEREO, SVOR, VIDCOMP, VIDTOKEN, VSR, WAN, WAN22, valamint listán kívülről SAM 2 és gsplat.

**Referencia (45): NEM kizárt (István, 2026-11-27: "referenciát sosem zárunk ki, hisz mérni kell valamihez").** A Referencia-projektek mérési alapként (baseline) és összehasonlító mérésre maradnak a listán; nem a kiválasztott megoldás, de nem is kerülnek ki. A kizárt projektek száma ezért 75 helyett 30. A korábbi "kizárva" felsorolás: ANID (guoyww/AnimateDiff), ANILCM (G-U-N/AnimateLCM), CTRVIDEO (YBYBZhang/ControlVideo), DRAGNUWA (ProjectNUWA/DragNUWA), FATE (ChenyangQiQi/FateZero), SEEN (InSeokJeon/Seen_to_Scene), ANIPOR (Zejun-Yang/AniPortrait), AVATARMC (ruslanmv/avatar-renderer-mcp), FOMM (AliaksandrSiarohin/first-order-model), HALLO (fudan-generative-vision/hallo), JOY (jdh-algo/JoyVASA), SADT (OpenTalker/SadTalker), TALKPIPE (michael-borck/talking-head), THIN (yoyo-nb/Thin-Plate-Spline-Motion-Model), VEX (tlkh/v-express), W2L (OpenTalker/video-retalking), ANYONE (MooreThreads/Moore-AnimateAnyone), DANCE (LiansongX/Dance-Any-One), MAGIC (magic-research/magic-animate), DEEPREM (satoshiiizuka/siggraphasia2019_remastering), DVD (m-tassano/denoising-flash), EDVR (xinntao/EDVR), ENH (TNTwise/REAL-Video-Enhancer), ESTRNN (sbunn3/ESTRNN), TCVC (zhangmozhe/Deep-Exemplar-based-Video-Colorization), VRT (JingyunLiang/VRT), RIFE (hzwer/ECCV2022-RIFE), E2FGVI (MCG-NKU/E2FGVI), FUSE (ruiliu-ai/FuseFormer), STTN (researchmm/STTN), VREMOVE (oguzakif/video-object-remover), MONEY (harry0703/MoneyPrinterTurbo), OPENM (calesthio/OpenMontage), PIXELLE (AiuniAI/Pixelle-Video), SCRIPTV (trilogy-group/ttv-pipeline), SHORT (RayVentura/ShortGPT), VIDEDITOR (showlab/VideoDirectorGPT), DREAMG (dreamgaussian/dreamgaussian4d), NVS (graphdeco-inria/on-the-fly-nvs), SPLAT (guanjunwu/4DGaussian-Splatting), EDDEN (facebookresearch/denoiser), DIAM (eloialonso/diamond), DREAMFOR (NVlabs/DriveDreamer), DRIVE (OpenDriveLab/DriveDreamer), OASIS (etched-ai/open-oasis)

**Kizárva – Kihagyás (10):** COMFY (comfyanonymous/ComfyUI), COMFY314 (Be-As-One/comfyui-wan2.2), HUN (Tencent/HunyuanVideo), MUSE (TMElyralab/MuseTalk), WAV (Rudrabha/Wav2Lip), VIDEOINP (sczhou/ProPainter), GS (graphdeco-inria/gaussian-splatting), INSTANT (NVlabs/instant-ngp), DREAMER (danijar/dreamerv3), SHADOW (Shaadalam9/traffic-pipeline)

**Kizárva – Tartalék (11):** COG (zai-org/CogVideo), LTX (Lightricks/LTX-Video), PYRAMID (jy0205/Pyramid-Flow), POSE (TMElyralab/MusePose), REALVSR (ckkelvinchan/RealBasicVSR), AMT (MCG-NKU/AMT), FILM (google-research/frame-interpolation), IFR (ltkong218/IFRNet), VANISH (calledit/VideoVanish), COSMOSP (nvidia-cosmos/cosmos-predict2), COSMOT (nvidia-cosmos/cosmos-transfer2)

**Kizárva – Értékelendő (Rust) (8):** BRAIN (swedishembedded/brain), CV (FerrisMind/candle-video), MERC (antutroll27/mercury-motion), NFRAME (ChaosRealmsAI/NextFrame), ONDA (onda-engine/onda-engine), RUSTMOTION (sjkim1127/rust-motion), VCR (coltonbatts/VCR), VIDGEN (RaaSaaR-org/vidgen)

**Kizárva – Elsődleges (1):** MANIM (ManimCommunity/manim)

A pipeline-minták (OPENM, PIXELLE, MONEY, SHORT stb.) kizártak mint kód; a CFA4 saját M8 pipeline-ja nem veszi át őket.

### 7.9 Lefedettségi garancia: mind a 200 típus (István, 2026-11-27)

István: ha a 200 képesség bármelyike hiányzik, gondban leszünk. Ezért a terv szabálya: **egyik típus sem maradhat megoldás nélkül, és egyiket sem zárjuk ki a funkciók közül.** A kísérő CSV új `Lefedettség` és visszaállított `Tartalék (2. hely)` oszlopa mutatja az állapotot.

| Lefedettség | Darab |
|---|---:|
| megoldás + modell | 127 |
| összeállítás, ideiglenes | 37 |
| CFA4-nek kell megírnia | 34 |
| HIÁNYZIK (kihagyva) | 2 |

**Mit jelent:** „megoldás + modell” = kiválasztott projekt, még mérés előtt; „összeállítás, ideiglenes” = 2+ projekt kombinációja, nem kipróbálva; „CFA4-nek kell megírnia” = nincs kész projekt, a CFA4 saját renderere vagy algoritmusa adja (a donor-jelöltekkel, 7.8). **„HIÁNYZIK” = a terv jelenleg nem fedi: ezt a 181 (orvosi) és 190 (megfigyelési) típust korábban kihagytam, ami ellentmond a garanciának.** Javaslat: mindkettő kapjon megoldást a generikus M1 képességgel (WAN22) és külön szabályzatot (projektenkénti nyilatkozat, „AI által módosított” jelölés, mint az arccserénél); a döntés a D7 lesz.

**Ellenőrzés kapunként:** egy kapu nem zárható, amíg a hozzá tartozó típusoknak nincs mért megoldása; a típuslefedettségi mutató („hány típus érhető el legalább egy mért képességgel”, ma 0) a kapu kilépési feltétele.

---

### 7.10 Donorkeresés a 34 "CFA4-nek kell megírnia" típushoz (István, 2026-11-27)

István szerint nem kell mindent megírni: előbb létező nyílt projekteket keresünk donornak. A nyelv nem szűrő (nem kell Rust), az NC-licenc sem önmagában. A jelöltek licencét 2026-11-27-én élő forrásból (raw LICENSE fájl) ellenőriztem; az utolsó commit dátuma egyiknél sem olvasható (az API le van tiltva), ezért a CSV-ben "nem sikerült" áll. Fájl: `cfa4-ai-200-donorok.csv`.

| Típuscsoport | Javasolt donor(ok) | Licenc |
|---|---|---|
| 2D/vektor/mozgásgrafika, kinetikus tipográfia, infografika, adat-videó (51, 54, 57-60, 157) | Manim, motion-canvas, lottie-web | MIT |
| Pixel art / sprite (55, 56) | lottie-web a megjelenítéshez; a LibreSprite licence GPL-2.0 (a "vagy későbbi" nem látszik), ezért nem használható igazolás nélkül | MIT / GPL-2.0 |
| Tudományos, digitális iker, műhold, időjárás, folyamat (182-188) | Blender (bpy szkript) | GPL |
| Szintetikus tanítóvideó (189) | Kubric, BlenderProc | Apache-2.0 / GPL-3.0 |
| Hang-vezérelt videó (6, 122, 124-126) | librosa, beat_this, aubio (madmom: a modellek CC BY-NC-SA, D12 szerint) | ISC / MIT / GPL-3.0 |
| Stabilizálás, rolling shutter, zoom/pan (115, 116, 173) | Gyroflow (Rust), vid.stab, OpenCV | GPL-3.0 / LGPL-2.1+ / Apache-2.0 |
| Film grain (113) | SVT-AV1 grain szintézis mint referencia | BSD-3-Clause-Clear |
| Generatív kompozitálás (139) | diffusers | Apache-2.0 |
| 191-197 | nem külön megoldás: a kiválasztott videógenerátorok fedik; a besorolás pontosítandó | |

Maradék saját kód: a CFA4 kötőrétege (a worker-protokoll, a képesség-leíró S1), a tudományos típusok sablonjai és a film grain rekonstrukció.

**Újraellenőrzött "Kihagyás" repók (2026-11-27, élő LICENSE/README):** ComfyUI GPL-3.0 és comfyui-wan2.2 GPL-3.0 (nem kizártak, ComfyUI A opció); MuseTalk MIT (régi környezet: Python 3.10, CUDA 11.8, mmcv); dreamerv3 MIT; traffic-pipeline MIT; HunyuanVideo licence kizárja az EU-t, az UK-t és Dél-Koreát (marad kizárva); ProPainter (S-Lab, NC), gaussian-splatting (Inria, kutatási), instant-ngp (NVIDIA NC) és Wav2Lip (nincs licencfájl, README: NC) csak NC miatt voltak kizárva, ez D12 szerint egyenként dönthető. A 45 "Referencia" repó ellenőrzése még hátra van.

## 8. Egységes döntési lista (mind elfogadva)

Ha nem válaszolsz, az ajánlott nem lép életbe, a terv tervezet marad.

| # | Kérdés | Ajánlás | Miért |
|---|---|---|---|
| D1 (ELFOGADVA, István 2026-11-27) | A feltöltött 200×5 lista és a meglévő besorolás azonos tartalom: a meglévő CSV-k a mérvadóak, a lista csak ellenőrzés volt? | **Igen** | Eltérés nincs; kettős nyilvántartás felesleges |
| D2 (ELFOGADVA, István 2026-11-27) | A 200 típus keresési és menücímke, a motor 32 képességet ismer (S1)? | **Igen** | Ez már a meglévő besorolás szerkezete; a kapuk így mérhetők |
| D3 (ELFOGADVA, István 2026-11-27) | COMFY és COMFY314 átsorolása „Kihagyás”-ról „Értékelendő (ComfyUI-worker)”-re (a 2026-11-22-i döntés miatt) | **Igen** | Különben a ComfyUI-ra épülő típusok látszólag jelölt nélkül maradnak |
| D4 (ELFOGADVA, István 2026-11-27) | GS (Inria) helyett gsplat a 13 érintett típusban; Python 3.14 nem szűrő, hanem információs mező (`python_requires`) | **Igen** | ADR 0008 8. és 6. pont már így dönt |
| D5 (ELFOGADVA, István 2026-11-27) | Az időbeli konzisztencia-mérés (S2) és a három jobosztály (S3) bekerül az ADR 0008-ba kiegészítésként, küszöbértékek nélkül (kapunál mérve) | **Igen** | Jogos új pont a hibrid dokumentumból; költsége kicsi |
| D6 (ELFOGADVA, István 2026-11-27) | A YouTube-téma külön, kis terv (CFA4-YT-INTEGRATION-001) az AI-rétegen kívül: hivatalos API-s feltöltés igen, YouTube-letöltés nincs (V-9), az AI-réteg nem hív YouTube-ot | **Igen** | A letöltés tiltott, a feltöltés nem AI |
| D7 (ELFOGADVA, István 2026-11-27) | A 181 (orvosi) és 190 (megfigyelési) típus is kap megoldást (generikus M1 képesség + szabályzat: nyilatkozat és „AI által módosított” jelölés), nem marad ki; a 182 és 185 sablonként marad | **Igen** | A lefedettségi garancia (7.9): egyik típus sem hiányozhat |
| D8 (ELFOGADVA, István 2026-11-27) | Az üres 96 helyre nem keresünk új jelöltet, amíg egy képességnek nincs szüksége rá | **Igen** | Az 5×200 rács kitöltése nem cél |
| D11 (ELFOGADVA, István 2026-11-27) | A 7.7 pont kizárási listája (75 projekt) végleges, vagy van, amit visszahozol? | **Végleges** | István: ami nem kell, azt zárjuk ki, ne hasonlítgassuk |
| D12 (ELFOGADVA, István 2026-11-27) | Az NC-licencű projektek (SONIC, RVRT, STEREO, VIDCOMP-súly, LIVE/MOLD InsightFace) külön folyamatú, letöltött workerként engedélyezettek egyenként; a DEOLD (archivált) és a régi CUDA 11.x környezetű projektek helyett új jelöltet keresünk, vagy külön környezetet kérünk indoklással? | **NC worker igen; archivált és régi környezetű projektnél új jelölt vagy indokolt külön környezet** | Az NC nem kizáró ok, de a közös CUDA 12.x szabály és a karbantartás igen |
| D13 (ELFOGADVA, István 2026-11-27) | A 34 "CFA4-nek kell megírnia" típusnál a 7.10 szerinti donorokat használjuk (nyelv és NC nem kizáró ok), saját kód csak a kötőrétegben és ott, ahol nincs donor? | **Igen** | Kevesebb kód; a licenc- és környezetszabályok maradnak |
| D10 (ELFOGADVA, István 2026-11-27) | A 7.6 pont kiválasztási szabálya és a típusonkénti választás (kísérő CSV) elfogadható a licenc- és mérési ellenőrzésig, vagy a „gyenge” és „alacsony” sorokat külön átnézed? | **Igen, az „erős” és „közepes” elfogad; a „gyenge”, „alacsony” sorokat a kapu előtt mérjük** | Licenc és futtatás nélkül csak javaslat |
| D9 (ELFOGADVA, István 2026-11-27) | A hangminták opcionális, helyi, csak tesztelési célú fixture-ök (HT-1…HT-9), nem kerülnek a repóba és nem tanítóadatok; a referenciacímkét István adja vagy hagyja jóvá | **Igen** | Teszthasználat szabad (István, 2026-11-27); terjesztés, repó és tanítás kizárt |

Jóváhagyás után a következő lépés: (0) a 7.6 választás beírása a CSV-be (már megvan a kísérő CSV-ben); (1) dokumentációs PR az ADR 0008 kiegészítéséről (S1–S3, 9. pont ütközései) és a CSV-k frissítéséről (képesség-azonosító oszlop, lefedettségi mutató), Ready for review + Gazda-issue a beolvasztási sorrenddel (Gazda #1705); (2) a 32 képesség leírója az SDK manifest szerint, kód nélkül; (3) a YouTube-terv megírása, ha D6 igen.

---

## 9. Korlátok (mit nem tettem)

- **Nem hallgattam meg** a hangmintákat, nem futtattam beszédfelismerést és VAD-ot; a 6.1 mért értékek, a tartalom a fájlnevekből következik.
- A repók licencét, archiváltságát és Python/CUDA-követelményét **élő GitHub-oldalról** ellenőriztem 2026-11-27-én (7.8 pont); négy rossz hivatkozást kijavítottam. Az utolsó commit dátuma 4 repónál nem sikerült (sebességkorlát, tartós hiba vagy másik néven szolgáló oldal). A működést egyik projektnél sem futtattam.
- Az üres-hely szám típusban 43 (a mért), az egyesített másik terv 44-et írt; a típusszámok a kísérő CSV-ből ellenőrizhetők. A 
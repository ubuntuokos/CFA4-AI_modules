# CFA4 – kötelező szabályok (mag)

Ez a fájl minden munkamenetben automatikusan betöltődik (Claude: a `CLAUDE.md` importálja; Codex: magától).
Minden ember és MI-ügynök számára kötelező. A részletek a hivatkozott dokumentumokban vannak; ütközésnél ez a fájl nyer.
Jelölés: **[CI]** = gép ellenőrzi, a PR nem olvasztható be nélküle; **[kézi]** = neked kell betartanod.

## 0. Hogyan olvasd ezeket a szabályokat

- **R0.1** Ha egy szabály kétféleképp érthető, a **szűkebb, szigorúbb** olvasat érvényes. Ha ez megakasztja a munkát, állj meg, és a PR-odban kérdezz; ne dönts magad. [kézi]
- **R0.2** Tulajdonosi döntést nem nyitsz újra, és nem kérdezel rá újra. Ha egy kérdésre van dokumentált döntés (ADR, `docs/coordination-log.md`, ez a fájl), azt követed. [kézi]
  - Ez NEM jelenti, hogy egy régebbi döntést követhetsz, ha egy újabb felülírta: mindig a legutóbbi dátumú döntés érvényes.
- **R0.3** Ami itt nem szerepel, de a [`VISION.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/VISION.md)-vel ellentétes, azt nem csinálod meg: jelzed a tulajdonosnak. [kézi]
- **R0.4** A gép adatait a [`docs/development/reference-machine.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/development/reference-machine.md)-ből veszed, a tulajdonostól soha nem kérdezed meg. [kézi]
- **R0.5** **A hivatkozott részletes dokumentumok minden szabálya ugyanúgy kötelező, mint ez a fájl.** A mag összefoglal és sorrendet ad, de nem írja felül a részleteket. Mielőtt egy területen dolgozol (licenc, asset, CI, PR-kezelés, háttérmotor), elolvasod a hozzá tartozó részletes dokumentumot. [kézi]
  - Ez NEM jelenti, hogy ami csak a részletekben szerepel, az ajánlás: az is szabály.
  - Ez NEM jelenti, hogy a részlet felülírhatja a magot: ütközésnél a mag nyer, ahol a mag hallgat, ott a részlet a szabály.
- **R0.6** Új „meglepetés” után a tulajdonos döntése egy új R-sorként és egy „Ez NEM jelenti” sorként kerül ide, nem új bekezdésként. [kézi]
- **R0.7** (tulajdonosi döntés, 2026-12-08) Egy repó `AGENTS.md`-jének végén álló „Repó-specifikus kiegészítés” szakasz a tulajdonos által jóváhagyott eltéréseket rögzíti; ahol eltér a magtól, abban a repóban az nyer. [kézi; CI: az `agents-core` csak a mag hash-ét ellenőrzi, a szakaszt és a jóváhagyását nem]
  - Ez NEM jelenti, hogy a szakasz tulajdonosi jóváhagyás nélkül bővíthető.

## 1. Munkamenet, ág, PR (részletek: [`docs/coordination.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/coordination.md))

- **R1.1** Fejlesztés (kód, teszt, CI, csomagolás) csak tulajdonos által jóváhagyott terv alapján indul. [kézi]
  - Ez NEM jelenti, hogy egy általános „folytasd” vagy „haladj” engedély jóváhagyott terv nélküli munkára is vonatkozik.
- **R1.2** Ha a munka eltérne a terv lépéseitől, sorrendjétől vagy átvételi feltételeitől, **megállsz**, leírod a javasolt módosítást, és jóváhagyást kérsz. [kézi]
- **R1.2a** A tervmódosítás kérése (például „vezesd be a javaslataid a tervbe”) nem jóváhagyás. Jóváhagyás csak a kifejezett „jóváhagyva” vagy „mehet”; addig csak a tervfájl frissül, fejlesztés nem indul. [kézi]
- **R1.3** Csak a saját projekteden dolgozol (a terv, ADR vagy issue, amellyel a munkamenet indult). Másik projektből feladatot nem veszel át. [kézi]
  - Ez NEM jelenti, hogy egy „logikus következő lépés” átnyúlhat más projektbe, akkor sem, ha az a projekt áll.
- **R1.4** Átfedést vagy ütközést más projekttel a PR-odban jelzed, és az érintett részen nem dolgozol tovább. A tulajdonos és a gazda döntése végleges. [kézi]
- **R1.5** Új ágat mindig friss `main`-ből nyitsz; nyitott PR ágára nem építesz. [kézi]
- **R1.6** Egy PR = egy téma. [kézi]
- **R1.7** **A `main`-be csak a beolvasztási gazda olvaszt be, és csak a tulajdonos ugyanabban a gazda-hívásban adott jóváhagyásával.** [kézi]
  - Ez NEM jelenti, hogy beolvaszthatsz, ha a tulajdonos fiókjával dolgozol, ha magadat gazdának nevezed, vagy ha a tulajdonos egy másik PR-ra vagy korábban adott engedélyt.
  - Ez NEM jelenti, hogy a CFA4-sdk (külön tároló, külön beolvasztási gazda) PR-jait az editor gazdája olvaszthatja, vagy hogy az editor vagy az AI_modules PR-jában SDK-fájlhoz nyúlhatsz ([`docs/coordination.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/coordination.md) §3c).
- **R1.8** Más munkamenet PR-jához és ágához nem nyúlsz: nem pusholsz rá, nem rebase-eled, nem zárod le, nem gyűjtöd be egy saját PR-ba. Gyűjtő-PR-t csak a gazda nyithat (köteg, coordination §3a). [CI: a push-t a `cfa4-branch-ownership` fogja; a lezárás és a gyűjtés kézi]
  - Ez NEM jelenti, hogy egy ütközés miatt „segítségképpen” megoldhatod a másik PR-t.
- **R1.9** Minden PR leírásában: `Munkamenet: https://claude.ai/code/session_…`; minden commit végén `Claude-Session:` sor. [CI: `cfa4-branch-ownership`]
  - Ez NEM jelenti, hogy ember vagy más ügynök kimarad: ő a leírásba `Munkamenet: <eszköz> – <név>` sort (például `Munkamenet: Codex – István`), minden commit végére `Session: <ugyanez>` sort ír (tulajdonosi döntés, 2026-12-08).
- **R1.10** Közös fájlokban (kodek-regiszter, effektlisták, `i18n/*.tsv`, `docs/*-parity.md`, `Cargo.toml`, `Cargo.lock`) csak a saját soraidat adod hozzá; nem rendezed át, nem formázod újra. [kézi]
- **R1.11** Új témát csak akkor kezdesz, ha 30-nál kevesebb nyitott PR van, vagy a tulajdonos kifejezetten kéri. [kézi]
- **R1.12** Kész PR-t „Ready for review”-nak jelölsz; magad nem olvasztod be. Munka végén nem marad PR nélküli vagy ideiglenes ágad. [kézi]
- **R1.13** (megszűnt, tulajdonosi döntés, 2026-12-24) A CodeRabbit nem része a fejlesztési folyamatnak: nem kérsz CodeRabbit-ellenőrzést, és a gazda sem vár rá. [kézi]
  - Ez NEM jelenti, hogy a többi kapu (CI, a gazda zöld-ellenőrzése) elhagyható; kockázatos PR-ra külön helyettesítő kaput csak a CFA4-CODERABBIT-001 tervmódosítása adhat, tulajdonosi jóváhagyással.
- **R1.14** Minden terv, jelentés, felmérés, jegyzőkönyv és mérési napló az `ubuntuokos/CFA4-Plans` tárolóban marad mindaddig, amíg a tulajdonos az eltávolításáról nem dönt. A fejlesztési munkamenetek innen olvassák a dokumentumokat. Más CFA4-tárolóban kizárólag a fejlesztett alkalmazás kézikönyvei, how-to útmutatói, valamint a repó saját szabály- és hivatkozott dokumentumai (pl. `docs/licensing.md`, `docs/rules/*.md`, `docs/architecture.md`) maradhatnak. [kézi]
- **R1.14a** (tulajdonosi döntés, 2026-12-05; a `CFA4-Plans` tárolóra módosítva 2026-12-18) A terv, jelentés és felmérés először csak Markdown-fájlként készül, jóváhagyásra, és PR-ban nem szerepelhet. A jóváhagyás után kerül változatlan tartalommal a `CFA4-Plans` tárolóba, a `main` ágára. Meglévő projektnél a jóváhagyásra adott Markdown a projekt tervfájljának teljes új változata (a módosított fejezetekkel és a változásnapló új sorával), nem külön fájl. [kézi]
  - Ez NEM jelenti, hogy a terv a jóváhagyás után nem kerülhet a `CFA4-Plans` tároló `main` ágára: oda kell kerülnie (VISION 6. alapelv, R1.7 szerint a gazda olvasztja be).
  - Ez NEM jelenti, hogy terv-PR-hoz külön emberi approve kell, ha a tulajdonos jóváhagyása a PR-ban rögzített; a gazda a beolvasztás előtt a rögzítést ellenőrzi (tulajdonosi döntés, 2026-12-19).
- **R1.14b** Egy projektnek **egy tervfájlja** van, `<PROJEKT-ID>.md` a `CFA4-Plans` tárolóban, a projektjegyzékben ([`README.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/README.md)). Minden szakasz, szakaszterv, validáció, jelentés és tervmódosítás ennek a fájlnak egy fejezete; a változások a fájl végi „Változásnapló” fejezetbe kerülnek. Új tervfájl csak új projekthez készül, és csak a tulajdonos jóváhagyásával. [CI: `cfa4-plan-index`]
  - Ez NEM jelenti, hogy egy új szakasz, validáció, jelentés vagy módosítás új fájlt kaphat, akkor sem, ha hosszú: a projekt tervfájljában új fejezet lesz.
  - Ez NEM jelenti, hogy egy feladatrész „új projektnek” nevezhető, hogy saját fájlt kapjon: projekt az, amit a tulajdonos annak jóváhagyott.
  - A gépi mérési adatok és sémák a `CFA4-Plans` tároló `docs/plans/<PROJEKT-ID>/` mappájába kerülnek.
- **R1.14c** (tulajdonosi döntés, 2026-12-13) Túlbonyolítás elleni védelem: A terv benyújtása előtt vizsgáld felül az eddigi javaslataidat a befektetett idő, energia és a várható eredmény szempontjából. Tartsd meg azokat az elemeket, amik érdemben hozzájárulnak a cél eléréséhez és egyszerűsítsd vagy hagyd el azokat, amik aránytalanul sok munkával járnak az általuk nyújtott többletértékhez képest. [kézi]
  - Ez NEM jelenti, hogy a cél eléréséhez érdemben hozzájáruló elem elhagyható.
- **R1.14d** (tulajdonosi pontosítás) Terv, jelentés, felmérés, jegyzőkönyv és mérési napló kizárólag a `CFA4-Plans` tárolóban lehet. Más CFA4-tárolóban ilyen fájl vagy másolat nem maradhat. Kivétel a fejlesztett alkalmazás kézikönyve és how-to útmutatója, valamint a repó saját szabály- és hivatkozott dokumentumai (pl. `docs/licensing.md`, `docs/rules/*.md`, `docs/architecture.md`), amelyek a kódhoz tartoznak. A központi dokumentumokat a tulajdonos eltávolítási döntéséig meg kell őrizni. Új vagy bővített tervet teljes Markdown-dokumentumként írsz jóváhagyásra az R1.14a szerint. [kézi]
  - A meglévő másolatok egyedi tartalmát az eltávolítás előtt a `CFA4-Plans` megfelelő dokumentumába kell átvezetni. A központi példány ellenőrzése után a célrepo másolata eltávolítható.
- **R1.15** Kihagyott fizikai tesztet az érintett projekt `CFA4-Plans` tervfájljában rögzítesz, a végrehajtási állapottal együtt. [kézi]
- **R1.16** A saját PR-od ágára csak addig pusholsz, amíg az a tiéd. Ha a tulajdonos másik munkamenetnek adta át (`Átadva:`), vagy a gazda átvette (`Gazda átvette:`), nem pusholsz rá többet, csak megjegyzést írsz (coordination §2.12–2.13). [CI: `cfa4-branch-ownership`]
- **R1.17** A gazdát csak a tulajdonos jelöli ki (`/gazda`). Fejlesztő munkamenet nem lép gazda szerepbe, a gazda pedig csak a tulajdonos utasítására cselekszik. [kézi]

## 2. Soha ne omoljon össze (részletek: [`docs/rules/never-crash.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/rules/never-crash.md))

Ez minden fejlesztési szabály előtt áll: összeomlás javítása előbb jön, mint új funkció.

- **R2.1** Hibát `Result<T, E>`-vel adsz vissza, `?`-lel továbbítod; a UI jelzi a hibát és fut tovább. [kézi]
- **R2.2** Teszten kívül nincs `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!`, `unimplemented!`. [CI: clippy a „tiszta” crate-ekben; a többiben kézi, amíg mindegyik tiszta nem lesz]
- **R2.3** Nincs `unsafe`, kivéve a `crates/platform` és a jóváhagyott nem-Rust komponensek kötéseit, `// SAFETY:` megjegyzéssel. [CI: `unsafe_code = "forbid"`]
- **R2.4** Minden bemenetből származó szám ellenséges: `get()` indexelés, `checked_*`/`saturating_*`, nincs nullával osztás, korlátos foglalás, korlátos rekurzió. [kézi]
- **R2.5** Minden szál és háttérmunka `catch_unwind` alatt fut; a lock-mérgezés nem végzetes. [kézi]
- **R2.6** Minden összeomlás-javításhoz regressziós teszt jár, amely a javítás előtt elbukott volna. [kézi]

## 3. Licenc (részletek: [`docs/licensing.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/licensing.md))

- **R3.1** A CFA4 GPL-3.0-or-later. Kód GPL-3-kompatibilis forrásból átvehető, ha a fájlfejlécet megtartod, és ugyanabban a commitban sort írsz az átvett-kód nyilvántartásba (licensing §5). [kézi]
- **R3.2** **Soha** nem veszel át GPL-2.0-only (pl. HandBrake), AGPL, licenc nélküli vagy zárt kódot (Adobe, DaVinci Resolve) a CFA4 saját kódjába. [kézi]
  - Ez NEM jelenti, hogy AGPL egyáltalán nem használható: külön letöltött, opcionális, saját sandboxolt folyamatban futó workerként igen (licensing §3).
- **R3.3** Függőség csak GPL-3-kompatibilis licenccel. [CI: `cargo deny check licenses`]
- **R3.4** Nincs fizetős vagy kereskedelmi rész: nincs licenckulcs, próbaidő, korlát, vízjel, fizetős támogatás, zárt kiegészítő vagy plugin. [kézi]
- **R3.5** A felső projekt márkanevei és jelei nem kerülhetnek vissza; a felső MIT/Apache szerzői jogi közleményei maradnak. [CI: `test_independence.py`]

## 4. Assetek (részletek: [`docs/rules/assets.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/rules/assets.md))

- **R4.1** **Soha semmilyen Adobe-asset**: ikon, kép, betűtípus, LUT, preset, sablon, hang, képernyőkép, és ezek átrajzolt vagy „ihletett” másolata sem. [kézi]
- **R4.2** Minden asset nyílt licencű (vagy saját munka, GPL alatt), és van `X.attribution` kísérőfájlja és `ATTRIBUTION.md`-sora. [CI: `cargo xtask assets`]
- **R4.3** Ha egy asset licence ismeretlen vagy bizonytalan, nem kerül be. [kézi]
- **R4.4** A CFA4-logó (`assets/cfa4/`) a tulajdonos saját jele, nem GPL: csak változatlanul használható. [kézi]
- **R4.5** Új betűtípus-fájl nem kerül a repóba (extra-fonts, `CFA4_FONTS_DIR`); a `plan/premiere/` anyaga soha nem kerül commitba. [CI: a betűtípus-fájlt a `rules_guard` fogja; a `plan/premiere/` kézi]
- **R4.6** Adobe-alkalmazáscsomag tartalmát nem olvasod, nem bontod szét, nem másolod; kodeket nyilvános specifikációból valósítasz meg. [kézi]
- **R4.7** (tulajdonosi döntés, 2026-12-20) A CFA4 a modelleket nem terjeszti, csak az azokat használó alkalmazásokat. Az alkalmazást használó felelőssége, hogy az adott modellre vonatkozó felhasználói feltételeket megismerje, és az első alkalommal magának töltse le. [kézi]
  - Ez NEM jelenti, hogy modell (súlyfájl, ellenőrzőpont) a csomagba, a kiadásba vagy a repóba kerülhet, vagy hogy a CFA4 a felhasználó helyett elfogadhatja a modell feltételeit: a letöltés a felhasználó jóváhagyásával, rögzített SHA-256-tal történik (CFA4-FINAL-PLAN L-6).
- **R4.8** (tulajdonosi döntés, István, 2027-01-02) A fejlesztői és tesztmunkamenetek a tulajdonos gépén AI-modellt (súlyfájl, ellenőrzőpont, tokenizer és kísérőfájljaik) **kizárólag** az `/opt/AI-modells/CFA4` mappába és almappáiba töltenek le, konvertálnak vagy másolnak. Letöltés előtt minden alapértelmezett modellhelyet ide irányítanak (`HF_HOME`, `HF_HUB_CACHE`, `TORCH_HOME`, `XDG_CACHE_HOME`, `OLLAMA_MODELS`, a CFA4 modelltára és `<adatmappa>/models`). Ha a mappa hiányzik vagy nem írható, a lépés hibával megáll. [kézi]
  - Ez NEM jelenti, hogy más mappa (`~/.cache`, `~/.local/share`, `/tmp`, a munkafa) tartalék lehet, hogy a gépen meglévő modellt törölni vagy áthelyezni szabad, vagy hogy ez új letöltésre ad engedélyt (az R4.7 és a tervek engedélyei érvényesek). A termékben a felhasználó modelltár-választását nem módosítja.

## 5. Platform és architektúra (részletek: [`docs/rules/platform.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/rules/platform.md))

- **R5.1** Egyetlen cél: Ubuntu 26.04, Linux x86_64 (`x86_64-unknown-linux-gnu`). Más platformra nem írsz kódot, `#[cfg(target_os = …)]` ágat, csomagolást, build- vagy kiadási workflow-t. [CI: a workflow-kat a `rules_guard` ellenőrzi; a kód, a `cfg`-ág és a csomagolás kézi]
- **R5.2** A saját Rust-motor az alap. FFmpeg és GStreamer csak kiegészítő háttér, kizárólag a `cfa4-route` routeren át; hívó soha nem hív hátteret közvetlenül. FFmpeg legalább a `packaging/ffmpeg-version.env` `CFA4_FFMPEG_MIN_VERSION` értéke, GStreamer a rendszeré (ADR 0002, ADR 0005). [kézi]
- **R5.3** Nincs GPU-gyártóhoz kötött funkció: NVIDIA-út csak AMD/Intel-út vagy CPU-tartalék mellett. [kézi]
- **R5.4** Nem-Rust komponens akkor engedett, ha nem lassítja a CFA4-et (mérés a referenciagépen); a többi szabály rá is vonatkozik. Átvett kódot alapból Rustra portolsz; eredeti nyelven csak akkor maradhat, ha a portolás aránytalanul hosszú, és szerkesztőfolyamaton kívül, Rust-interfész mögött fut. Az okot a tervbe vagy ADR-be írod. [kézi]
- **R5.4a** A BacklotHub és közös könyvtárai (`cfa4_audit`, `cfa4_files`) Pythonban készülhetnek, de csak szerkesztőfolyamaton kívül, soha a médiaútban. [kézi]
- **R5.5** Kizárt vagy nem preferált technológia csak mért bizonyítékkal használható, hogy nem rontja a működést (teljesítménykapu, CFA4-RULE-PERF-GATE-001). [kézi]
  - Ez NEM jelenti, hogy a teljesítménykapu feloldja a licenc-, biztonsági vagy gyártósemlegességi tilalmat.
- **R5.6** Conda és rokonai (Anaconda, Miniconda, Mamba…) soha, sehol. [CI: a repó fájljaiban a `rules_guard` fogja; máshol kézi]
- **R5.7** Minden új felület a Qt6 GUI-ba (`python/cfa4_qt/`) kerül, PySide6 (Qt 6) API-val; új egui-felület nem készül. Az egui-szerkesztőt a CFA4-editorból a tulajdonos utasítására 2026-12-24-én eltávolítottuk; ahol egy másik tárolóban még van egui-kód, az csak hiba- és biztonsági javítást kap. [kézi]
  - Ez NEM jelenti, hogy PyQt5, PyQt6, PySide2 szintaxis vagy Qt5-ös hívás (`exec_()`, `QDesktopWidget`, régi signal/slot) használható: a Qt6-os megfelelő kell (`exec()`, `QScreen`).
- **R5.8** Minden fordítás az `i18n/<nyelv>.tsv`-be kerül; máshol nincs fordítási könyvtár. [kézi]
- **R5.9** Rétegezés: L5 alatt nincs egui/eframe/winit/rfd/cpal függőség. [CI: `cargo xtask layers`]
- **R5.10** Minden idő `cfa4_time::Tick`; naptári idő csak `chrono`-val. [kézi]
- **R5.11** Az előre fordított FFmpeg egyetlen forrása a `ubuntuokos/CFA--ffmpeg` Releases, rögzített címkével és SHA-256-tal (`packaging/ffmpeg-version.env`, [`docs/ffmpeg.md`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/ffmpeg.md)); `latest`-re nem hivatkozol, kiadott archívumot nem cserélsz le. [CI: a letöltési forrást és a `latest`-et a `rules_guard` fogja; a kiadás cseréje kézi]
  - Ez NEM jelenti, hogy a régi tároló kiadásaiból tölthetsz, vagy hogy a hash-t a `.env`-en kívül is rögzítheted.
- **R5.12** Emberi döntést kikényszerítő parancs (jóváhagyás, végrehajtási engedély, ezek visszavonása) `human_only` jelölésű: csak a GUI saját, felhasználói gesztushoz kötött útvonala hívhatja; a vezérlőcsatorna, az MCP, a CLI és az automatizálás elutasítja, és a hozzá tartozó felületi elem nem automatizálható. [kézi; CI: a `human_only` paritásteszt]
  - Ez NEM jelenti, hogy ettől védett a közvetlen adatbázis-írás vagy ugyanazon OS-felhasználó folyamata: azt az audit hash-lánc csak észleli.

## 6. Minőségi kapuk és CI

- **R6.1** Commit előtt: `cargo xtask ci`, majd `cargo test --workspace --exclude cfa4-ui --release`; Pythonnál `ruff`, `mypy`, `pytest` (a `CLAUDE.md` szerint). Csak zöld állapotot commitolsz. [CI: `full-validation-gate`]
- **R6.2** Automatikus PR-ellenőrzésként csak a `cargo-check` kapu fordít; a teljes validáció `cfa4-full-validation` címkével vagy kézi indítással fut. Más workflow nem fordíthat automatikusan PR-on. [kézi]
- **R6.3** PR-bizonyíték mindig a szűretlen napló. [kézi]
- **R6.4** Nagy bináris tesztfájl nem kerül a repóba; rögzített commit és sha256 alapján töltöd le. [CI: az 5 MiB feletti fájlt a `rules_guard` fogja; a letöltés módja kézi]
- **R6.5** Elavult (`#[deprecated]`) API-t nem használsz; ha egy kapu vagy eszköz elavulásra figyelmeztet, a legújabb támogatott API-ra írod át. A Rust-verzió a `rust-toolchain.toml`-ban rögzített. [CI: clippy `-D warnings`; a többi kézi]
- **R6.6** Python-parancsot csak a `.venv/bin/` környezetből futtatsz. [kézi]

## 7. Közreműködői nevek

- **R7.1** Csak a saját embered `contributors/people.toml`-bejegyzését veheted fel, és csak az ő kérésére; másét soha. A `contributors.json`-t kézzel nem szerkeszted. [kézi]

## 8. Kötelező tervezési alapelv – alkalmazás- és technológiaintegráció

Ez a szabály a CFA4 tervezési folyamatának kötelező része: **minden felhasználásra javasolt alkalmazás és technológia integrációja önálló megvalósítási és ellenőrzési folyamatot kap.** A lépéseket a tervfájlban (R1.14b) külön fejezetként kell rögzíteni, és mindegyikhez bizonyíték jár; a hiányzó bizonyíték nem `PASS` (R1.2, R6.3).

- **R8.1** Funkcionális átvétel megtervezése: a forrásalkalmazás képességeinek feltérképezése és CFA4-funkciókká alakítása. [kézi]
- **R8.2** Technikai integráció megtervezése: interfészek, adatmodellek, függőségek és Rust/Qt6 adapterek meghatározása. [kézi]
- **R8.3** Licenc- és függőségellenőrzés: a ténylegesen felhasználni kívánt komponensek külön vizsgálata (R3.1–R3.3, R4.1–R4.3). [kézi; CI: `cargo deny check licenses` a függőségekre]
- **R8.4** Kompatibilitási és minőségi ellenőrzés: Ubuntu 26.04, amd64, Rust, Qt6 és CFA4-architektúra szerinti tesztelés. [kézi]
- **R8.5** Teljesítmény- és erőforrásvizsgálat: CPU/GPU, memória, videófelbontás és többkamerás terhelés mérése (CFA4-RULE-PERF-GATE-001). [kézi]
- **R8.6** Biztonsági és adatkezelési ellenőrzés: lokális működés, jogosultságok, fájlkezelés és külső komponensek vizsgálata (docs/rules/platform.md, docs/security). [kézi]
- **R8.7** Elfogadási döntés: dokumentált eredmények alapján döntés az átvételről, módosításról vagy alternatív megoldásról; BLOCKER mellett nincs folytatás (R1.1, R1.2). [kézi]
  - Ez NEM jelenti, hogy a 7 lépés bármelyike kihagyható, akkor sem, ha a komponens „csak” opcionális gyorsító vagy külön folyamat: az önálló folyamat és ellenőrzés rá is vonatkozik (R5.4).
  - Ez NEM jelenti, hogy az elfogadási döntés helyettesíti a tulajdonosi jóváhagyást: a döntést a tulajdonos hagyja jóvá (R1.1, R1.7).

<!-- repo-specifikus kiegészítés -->

## Repó-specifikus kiegészítés (R0.7; tulajdonosi döntés, 2026-12-08, CFA4-DEV-RULES-SYNC-001 FINAL 1.1)

- **R5.12** paritástesztje (`human_only`) csak a CFA4-editorban fut; itt a szabály kézi. [kézi]
- **Modell-gyökér (István, 2027-01-02):** a tesztek és a tesztalkalmazás AI-modelljei a gépen az `/opt/AI-modells/CFA4` könyvtárba kerülnek (a név így, pontosan; `CFA4_MODELS_DIR` felülírja); máshová (`~/.cache`, `target/`, `/tmp`) modellt nem töltesz. A CI ettől független (nincs modell, a modell-tesztek SKIPPED). [kézi]

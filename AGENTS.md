# CFA4 – kötelező szabályok (mag)

Ez a fájl minden munkamenetben automatikusan betöltődik (Claude: a `CLAUDE.md` importálja; Codex: magától).
Minden ember és MI-ügynök számára kötelező. A részletek a hivatkozott dokumentumokban vannak; ütközésnél ez a fájl nyer.
Jelölés: **[CI]** = gép ellenőrzi, a PR nem olvasztható be nélküle; **[kézi]** = neked kell betartanod.

- Sole supported build and release target: **Linux x86_64 / AMD64**
  (`x86_64-unknown-linux-gnu`). Do not add Android, AArch64/ARM64, RISC-V,
  Windows, macOS, FreeBSD or WebAssembly build/release workflows.
  Historical source and cross-platform Cargo.lock entries can remain until
  an audited refactor; do not manually delete transitive lockfile dependencies.
- CI: automatic PR/push checks must stay quick and non-compiling. Full Rust,
  Python, Qt6, vendored-library and FFmpeg tests require an explicit GitHub
  Actions workflow_dispatch or PR `cfa4-full-validation` label event (remove
  then re-add the label for a repeat). Verify all jobs before merge.
- Keep the existing Rust media engine. Python is permitted for development tooling and a
  separate Qt 6/PySide6 frontend; do not duplicate codecs in Python or break the Rust workspace.
- **Licence: GPL-3.0-or-later** (`LICENSE`; policy in [docs/licensing.md](docs/licensing.md)).
  This overrides every inherited "MIT OR Apache-2.0 only" / "no GPL/LGPL" rule below.
  - Code MAY be reused from GPL-3.0-compatible projects (GPL-2.0-or-later, GPL-3.0, LGPL,
    MIT/BSD/Apache-2.0/MPL-2.0…), e.g. Kdenlive, OpenShot, Audacity, Krita, Subtitle Edit:
    check every file header, keep the original copyright/licence headers and add a row to the
    reused-code register (docs/licensing.md §5) in the same commit.
  - NEVER reuse GPL-2.0-only (e.g. HandBrake), AGPL, unlicensed or proprietary code (Adobe,
    DaVinci Resolve) in CFA4's own code. Reimplement the capability or call the program as an external process.
  - **AGPL-3.0 as an optional worker** (owner decision 2026-11-22, lifts the blanket AGPL ban):
    AGPL-3.0 code and models (e.g. Ultralytics YOLO) may run only as a separately downloaded,
    optional worker in its own sandboxed process, like non-commercial workers (ADR 0008 §8); never in
    the CFA4 process, never copied or ported into CFA4's code, never a default; licence recorded,
    its source, and the corresponding source of each AGPL-licensed model or dataset
    component, offered with it (AGPL-3.0 §13). Details: `docs/licensing.md` §3.
  - Dependencies must pass `cargo deny check licenses` (`deny.toml`).
  - **No paid or commercial part** (owner decision 2026-11-08): never add paid extras, editions or
    workers, licence keys, trials, usage or resolution limits, watermarks or paid support tiers.
    CFA4 is supported only by voluntary donations, which unlock nothing. Never add proprietary
    plug-ins loaded into the CFA4 process (docs/licensing.md §4).
  - Inherited upstream code keeps its MIT/Apache notices (`LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`).
  - PySide6/Qt6 (LGPLv3) is compatible; bundling Qt/PySide binaries still needs a packaging review.
- Upstream brand names, marks and icons are removed from CFA4 and must not be reintroduced
  (`python/tests/test_independence.py` guards this). Retain the upstream MIT/Apache copyright
  notices in `LICENSE-MIT`, `NOTICE`, `vendor/*/NOTICE` and the `ATTRIBUTION.md` author columns.
- **GStreamer** ([ADR 0002](docs/adr/ADR-0002-gstreamer-backend.md)) is an optional supplementary
  backend in `crates/gstreamer` (`cfa4-gstreamer`, feature `gstreamer`, off by default), dynamically
  linked from the system (LGPL-2.1-or-later) through the safe gstreamer-rs API: no `unsafe`, no
  copied GStreamer code, no `ugly`/`libav` plugin sets in the plan. The Rust engine stays primary and
  is always the fallback; this is the one exception to the inherited "pure Rust in the product" rule.
- **GPU/accelerator vendor neutrality:** features must not depend on one GPU vendor. NVIDIA paths
  (NVDEC/NVENC, CUDA) are allowed only next to an AMD/Intel path (VA-API, Vulkan, NPU where
  available) or the CPU fallback.
- The Qt shell is a development prototype, NOT a completed migration from egui.
- Primary setup reference: [docs/development/linux.md](docs/development/linux.md).

- **R0.1** Ha egy szabály kétféleképp érthető, a **szűkebb, szigorúbb** olvasat érvényes. Ha ez megakasztja a munkát, állj meg, és a PR-odban kérdezz; ne dönts magad. [kézi]
- **R0.2** Tulajdonosi döntést nem nyitsz újra, és nem kérdezel rá újra. Ha egy kérdésre van dokumentált döntés (ADR, `docs/coordination-log.md`, ez a fájl), azt követed. [kézi]
  - Ez NEM jelenti, hogy egy régebbi döntést követhetsz, ha egy újabb felülírta: mindig a legutóbbi dátumú döntés érvényes.
- **R0.3** Ami itt nem szerepel, de a `VISION.md`-vel ellentétes, azt nem csinálod meg: jelzed a tulajdonosnak. [kézi]
- **R0.4** A gép adatait a [`docs/development/reference-machine.md`](docs/development/reference-machine.md)-ből veszed, a tulajdonostól soha nem kérdezed meg. [kézi]
- **R0.5** **A hivatkozott részletes dokumentumok minden szabálya ugyanúgy kötelező, mint ez a fájl.** A mag összefoglal és sorrendet ad, de nem írja felül a részleteket. Mielőtt egy területen dolgozol (licenc, asset, CI, PR-kezelés, háttérmotor), elolvasod a hozzá tartozó részletes dokumentumot. [kézi]
  - Ez NEM jelenti, hogy ami csak a részletekben szerepel, az ajánlás: az is szabály.
- **R0.6** Új „meglepetés” után a tulajdonos döntése egy új R-sorként és egy „Ez NEM jelenti” sorként kerül ide, nem új bekezdésként. [kézi]

## 1. Munkamenet, ág, PR (részletek: [`docs/coordination.md`](docs/coordination.md))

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
- **R1.8** Más munkamenet PR-jához és ágához nem nyúlsz: nem pusholsz rá, nem rebase-eled, nem zárod le, nem gyűjtöd be egy saját PR-ba. Gyűjtő-PR-t csak a gazda nyithat (köteg, coordination §3a). [CI: a push-t a `cfa4-branch-ownership` fogja; a lezárás és a gyűjtés kézi]
  - Ez NEM jelenti, hogy egy ütközés miatt „segítségképpen” megoldhatod a másik PR-t.
- **R1.9** Minden PR leírásában: `Munkamenet: https://claude.ai/code/session_…`; minden commit végén `Claude-Session:` sor. [CI: `cfa4-branch-ownership`]
- **R1.10** Közös fájlokban (kodek-regiszter, effektlisták, `i18n/*.tsv`, `docs/*-parity.md`, `Cargo.toml`, `Cargo.lock`) csak a saját soraidat adod hozzá; nem rendezed át, nem formázod újra. [kézi]
- **R1.11** Új témát csak akkor kezdesz, ha 30-nál kevesebb nyitott PR van, vagy a tulajdonos kifejezetten kéri. [kézi]
- **R1.12** Kész PR-t „Ready for review”-nak jelölsz; magad nem olvasztod be. Munka végén nem marad PR nélküli vagy ideiglenes ágad. [kézi]
- **R1.13** Kockázatos PR-on (coordination §2.9 listája) CodeRabbit-ellenőrzést kérsz, és csak hibátlanul adod át; máshol nem kérsz. [kézi]
- **R1.14** Minden terv, jelentés és felmérés Markdown-fájlként a `docs/plans/` mappába kerül; nem maradhat a beszélgetésben vagy külső felületen. A bevitel módját az R1.14a szabályozza. [kézi]
- **R1.14a** (tulajdonosi döntés, 2026-12-05) A terv, jelentés és felmérés először csak Markdown-fájlként készül, jóváhagyásra, és PR-ban nem szerepelhet. A jóváhagyás után kerül változatlan tartalommal a `docs/plans/` mappába, és onnan a `main`-re. [kézi]
  - Ez NEM jelenti, hogy a terv a jóváhagyás után nem kerülhet a `main`-re: oda kell kerülnie (VISION 6. alapelv, R1.7 szerint a gazda olvasztja be).
- **R1.15** Kihagyott fizikai tesztről sort írsz a [`docs/development/deferred-physical-tests.md`](docs/development/deferred-physical-tests.md)-be. [kézi]
- **R1.16** A saját PR-od ágára csak addig pusholsz, amíg az a tiéd. Ha a tulajdonos másik munkamenetnek adta át (`Átadva:`), vagy a gazda átvette (`Gazda átvette:`), nem pusholsz rá többet, csak megjegyzést írsz (coordination §2.12–2.13). [CI: `cfa4-branch-ownership`]
- **R1.17** A gazdát csak a tulajdonos jelöli ki (`/gazda`). Fejlesztő munkamenet nem lép gazda szerepbe, a gazda pedig csak a tulajdonos utasítására cselekszik. [kézi]

## 2. Soha ne omoljon össze (részletek: [`docs/rules/never-crash.md`](docs/rules/never-crash.md))

Ez minden fejlesztési szabály előtt áll: összeomlás javítása előbb jön, mint új funkció.

- **R2.1** Hibát `Result<T, E>`-vel adsz vissza, `?`-lel továbbítod; a UI jelzi a hibát és fut tovább. [kézi]
- **R2.2** Teszten kívül nincs `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!`, `unimplemented!`. [CI: clippy a „tiszta” crate-ekben; a többiben kézi, amíg mindegyik tiszta nem lesz]
- **R2.3** Nincs `unsafe`, kivéve a `crates/platform` és a jóváhagyott nem-Rust komponensek kötéseit, `// SAFETY:` megjegyzéssel. [CI: `unsafe_code = "forbid"`]
- **R2.4** Minden bemenetből származó szám ellenséges: `get()` indexelés, `checked_*`/`saturating_*`, nincs nullával osztás, korlátos foglalás, korlátos rekurzió. [kézi]
- **R2.5** Minden szál és háttérmunka `catch_unwind` alatt fut; a lock-mérgezés nem végzetes. [kézi]
- **R2.6** Minden összeomlás-javításhoz regressziós teszt jár, amely a javítás előtt elbukott volna. [kézi]

## 3. Licenc (részletek: [`docs/licensing.md`](docs/licensing.md))

- **R3.1** A CFA4 GPL-3.0-or-later. Kód GPL-3-kompatibilis forrásból átvehető, ha a fájlfejlécet megtartod, és ugyanabban a commitban sort írsz az átvett-kód nyilvántartásba (licensing §5). [kézi]
- **R3.2** **Soha** nem veszel át GPL-2.0-only (pl. HandBrake), AGPL, licenc nélküli vagy zárt kódot (Adobe, DaVinci Resolve) a CFA4 saját kódjába. [kézi]
  - Ez NEM jelenti, hogy AGPL egyáltalán nem használható: külön letöltött, opcionális, saját sandboxolt folyamatban futó workerként igen (licensing §3).
- **R3.3** Függőség csak GPL-3-kompatibilis licenccel. [CI: `cargo deny check licenses`]
- **R3.4** Nincs fizetős vagy kereskedelmi rész: nincs licenckulcs, próbaidő, korlát, vízjel, fizetős támogatás, zárt kiegészítő vagy plugin. [kézi]
- **R3.5** A felső projekt márkanevei és jelei nem kerülhetnek vissza; a felső MIT/Apache szerzői jogi közleményei maradnak. [CI: `test_independence.py`]

## 4. Assetek (részletek: [`docs/rules/assets.md`](docs/rules/assets.md))

- **R4.1** **Soha semmilyen Adobe-asset**: ikon, kép, betűtípus, LUT, preset, sablon, hang, képernyőkép, és ezek átrajzolt vagy „ihletett” másolata sem. [kézi]
- **R4.2** Minden asset nyílt licencű (vagy saját munka, GPL alatt), és van `X.attribution` kísérőfájlja és `ATTRIBUTION.md`-sora. [CI: `cargo xtask assets`]
- **R4.3** Ha egy asset licence ismeretlen vagy bizonytalan, nem kerül be. [kézi]
- **R4.4** A CFA4-logó (`assets/cfa4/`) a tulajdonos saját jele, nem GPL: csak változatlanul használható. [kézi]
- **R4.5** Új betűtípus-fájl nem kerül a repóba (extra-fonts, `CFA4_FONTS_DIR`); a `plan/premiere/` anyaga soha nem kerül commitba. [kézi]
- **R4.6** Adobe-alkalmazáscsomag tartalmát nem olvasod, nem bontod szét, nem másolod; kodeket nyilvános specifikációból valósítasz meg. [kézi]

## 5. Platform és architektúra (részletek: [`docs/rules/platform.md`](docs/rules/platform.md))

- **R5.1** Egyetlen cél: Linux x86_64 (`x86_64-unknown-linux-gnu`). Más platformra build- vagy kiadási workflow nem kerül be. [kézi]
- **R5.2** A saját Rust-motor az alap. FFmpeg és GStreamer csak kiegészítő háttér, kizárólag a `cfa4-route` routeren át; hívó soha nem hív hátteret közvetlenül. [kézi]
- **R5.3** Nincs GPU-gyártóhoz kötött funkció: NVIDIA-út csak AMD/Intel-út vagy CPU-tartalék mellett. [kézi]
- **R5.4** Nem-Rust komponens akkor engedett, ha nem lassítja a CFA4-et (mérés a referenciagépen); a többi szabály rá is vonatkozik. Átvett kódot alapból Rustra portolsz; eredeti nyelven csak akkor maradhat, ha a portolás aránytalanul hosszú, és szerkesztőfolyamaton kívül, Rust-interfész mögött fut. Az okot a tervbe vagy ADR-be írod. [kézi]
- **R5.4a** A BacklotHub és közös könyvtárai (`cfa4_audit`, `cfa4_files`) Pythonban készülhetnek, de csak szerkesztőfolyamaton kívül, soha a médiaútban. [kézi]
- **R5.5** Kizárt vagy nem preferált technológia csak mért bizonyítékkal használható, hogy nem rontja a működést (teljesítménykapu, CFA4-RULE-PERF-GATE-001). [kézi]
  - Ez NEM jelenti, hogy a teljesítménykapu feloldja a licenc-, biztonsági vagy gyártósemlegességi tilalmat.
- **R5.6** Conda és rokonai (Anaconda, Miniconda, Mamba…) soha, sehol. [kézi]
- **R5.7** Minden új felület a Qt6 GUI-ba (`python/cfa4_qt/`) kerül; az egui csak hiba- és biztonsági javítást kap. [kézi]
- **R5.8** Minden fordítás az `i18n/<nyelv>.tsv`-be kerül; máshol nincs fordítási könyvtár. [kézi]
- **R5.9** Rétegezés: L5 alatt nincs egui/eframe/winit/rfd/cpal függőség. [CI: `cargo xtask layers`]
- **R5.10** Minden idő `cfa4_time::Tick`; naptári idő csak `chrono`-val. [kézi]

- Never read, disassemble or copy anything inside Adobe application bundles; file names and listings only.
  Observe behaviour by using the app; never capture its Home screen, recent projects, account info or
  file browsers.
- Code reuse follows [docs/licensing.md](docs/licensing.md) §3 (CFA4 is GPL-3.0-or-later): GPL-3.0-
  compatible code (Kdenlive, OpenShot, Audacity, Krita, Subtitle Edit, MLT, Shotcut, LAME…) may be
  reused with intact headers and a register entry; never GPL-2.0-only (HandBrake…), AGPL or
  proprietary code. FFmpeg (LGPL-2.1-or-later, optional GPL-2.0-or-later parts) and x264/x265
  (GPL-2.0-or-later) still need a per-file header check before anything is reused.
- Implement codecs and formats from public specifications (ITU-T/ISO/IEC standards, IETF RFCs, the VP9
  and AV1 bitstream specs, SMPTE documents, published container specs) by default. Porting an existing
  implementation is allowed only when its licence is permitted by docs/licensing.md §3 and the port is
  recorded in the reused-code register. Record the spec edition used in the crate README.
- ffmpeg/ffprobe may be used only as external test oracles and fixture generators. They are never
  linked, bundled or shipped.
- Dependencies must use GPL-3.0-compatible licences, as listed in `deny.toml`
  (`cargo deny check licenses`). GPL-2.0-only and AGPL dependencies are not allowed (an optional AGPL
  worker is a separate program, not a dependency; owner decision 2026-11-22).

- **R6.1** Commit előtt: `cargo xtask ci`, majd `cargo test --workspace --exclude cfa4-ui --release`; Pythonnál `ruff`, `mypy`, `pytest` (a `CLAUDE.md` szerint). Csak zöld állapotot commitolsz. [CI: `full-validation-gate`]
- **R6.2** Automatikus PR-ellenőrzésként csak a `cargo-check` kapu fordít; a teljes validáció `cfa4-full-validation` címkével vagy kézi indítással fut. Más workflow nem fordíthat automatikusan PR-on. [kézi]
- **R6.3** PR-bizonyíték mindig a szűretlen napló. [kézi]
- **R6.4** Nagy bináris tesztfájl nem kerül a repóba; rögzített commit és sha256 alapján töltöd le. [kézi]

## 7. Közreműködői nevek

- **R7.1** Csak a saját embered `contributors/people.toml`-bejegyzését veheted fel, és csak az ő kérésére; másét soha. A `contributors.json`-t kézzel nem szerkeszted. [kézi]

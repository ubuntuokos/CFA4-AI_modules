# CFA4 FFmpeg Skill – Linux megvalósítási terv 1.1

> **Kanonikus példány: [CFA4-Plans `CFA4-editor/docs/plans/CFA4-FFMPEG-SKILL-PLAN-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-FFMPEG-SKILL-PLAN-001.md); ez a másolat nem érvényes** (a CFA4-Plans-ban a másik tároló példánya a legfrissebben elfogadott; István, 2026-12-19, CFA4-PLANS-DUPLIKACIO-001 10. fejezet). A szöveg alatta változatlan.


**Verzió:** FINAL 1.1 (jóváhagyva 2026-10-31, véglegesítve és újra jóváhagyva 2026-11-29)
**Dátum:** 2026-10-30; utolsó módosítás 2026-11-29
**Projekt:** CinemaFundArchitecture4 (CFA4)
**Állapot:** a tulajdonos (`ubuntuokos`) a tervet jóváhagyta és a fejlesztést 2026-11-29-én elindította. A `proxy` kikerült az első körből (döntés: 2026-11-29, döntéskártya). Az F0 első jelentése külön PR-ban van (`CFA4-FFMPEG-SKILL-F0-2026-11-29.md`). A terv szövege a tulajdonos jóváhagyott dokumentumának másolata; az alábbi bevezető „fejlesztés nem indul el” mondata a jóváhagyás előtti állapotot rögzíti.
**Kapcsolódik:** [ADR 0005](../adr/ADR-0005-media-backends.md), [`CFA4-SECURITY-001.md`](CFA4-SECURITY-001.md), [`CFA4-FFMPEG-9.1-001.md`](CFA4-FFMPEG-9.1-001.md)

---

2026-10-30 · Horváth H. István

A CFA4 az ffmpeg-skill 2.22.1 kiválasztott műveleteit egy új Rust crate-en (`cfa4-media-ops`) át, külső folyamatként futtatja, a saját FFmpeg-buildjével (9.1; a verzió egyetlen forrása a packaging/ffmpeg-version.env) és hálózat nélkül; minden terjesztett CFA4-csomagban benne van (.deb, AppImage, Flatpak, tarball). Ez a terv a PLAN-001 1.0 és az értékelés elfogadott javaslatainak összevonása; jóváhagyásra kerül elő, fejlesztés nem indul el nélküle, és nem készült hozzá kód.

## Döntések

A gazda 2026. október 30-án az alábbiakat rögzítette; a terv többi része ezekre épül.

| Döntés | Érték |
|---|---|
| Cél | Az ffmpeg-skill képességei a **CFA4 alkalmazásban**, nem Claude- vagy agent-skillként |
| Megvalósítási út | Rust műveleti API + izolált adapter (külső folyamat) |
| Platform | Linux x86_64, Ubuntu 26.04 |
| Szállítás | **Minden terjesztett csomagban benne van: .deb, AppImage, Flatpak, tarball** |
| Upstream-frissítés | **3 havonta**, szerződésdiffel és regressziós teszttel |
| Értékelés 13 javaslata | Elfogadva (GPU natív feladat, FFmpeg rögzítése, ASR/hálózat tiltva, saját engedélyezőlista stb.) |
| Hálózati védelem Flatpakon kívül | Az engedélyezőlista elég; nincs saját AppArmor-profil és hálózati névtér (2026-10-31); a hálózat tiltását a cfa4-sandbox (Landlock + seccomp) adja, mint minden CFA4-folyamatnál (CFA4-SECURITY-001 D3, D5) |
| H.264/HEVC újrakódolás | Nincs x264/x265; a korlátot elfogadjuk (2026-10-31). 2026-11-29: az alapbuildben szoftveres AV1 sincs, így az újrakódolás az adapteren át csak ProRes; a `proxy` kikkerült az első körből |
| Forrásfájl-hash | Teljes SHA-256 minden bemenetről, futás előtt és után (2026-10-31) |
| CPU-magok | Alapból 8 mag (a CFA4 minimális hardverkövetelménye), futáskor a tényleges hardverhez igazítva (2026-10-31) |
| Memóriakorlát | Az adott gépben lévő memória alapján; minimum 16 GB, ajánlott 32 GB (István, 2026-11-07, ADR 0006 / ACS); ez felülírja a 2026-10-31-i 32 GB-os minimumot (rendezve 2026-11-29) |
| Terv állapota | **Végleges, j****óváhagyva** (Horváth H. István, 2026-10-31; véglegesítve 2026-11-29). A 2026-11-29-i felülvizsgált változatot (Ellentmondások rendezése fejezettel) István 2026-11-29-én újra jóváhagyta, és a fejlesztést elindította; ez felülírja a 2026-10-31-i „csak a működő AI-réteg után” feltételt. A memória-minimum (16/32 GB) és a H.264/HEVC javaslat a jóváhagyással elfogadottnak tekintendő. Nyitva marad: támogatott Python-verziók (F0), halasztott csomagolási pontok. |

A CFA4 szabályai változatlanul érvényesek: AGENTS.md (nem crash-el, GPL-3, gyártósemlegesség), ADR 0004 (útválasztó) és ADR 0005 (FFmpeg ≥ 9.1, GPL-3, soha `--enable-nonfree`).

## Architektúra

Egy új L5-ös crate felel minden hívásért; a hívók (cfa4-cli, később a Qt6 panel és az MCP) csak ezt látják, a skillt soha közvetlenül.

- **`crates/media-ops`**** (****`cfa4-media-ops`****, L5).** Az `xtask` LAYERS listájába és a `docs/architecture.md` §1-be felveendő. Függőségek: serde, serde_json, thiserror, sha2 (már a lockfájlban).
  - `catalog`: az engedélyezőlista; műveletenként a szkript, a szerep (elemzés / végrehajtás / ellenőrzés) és minden elfogadott paraméter típussal.
  - `paths`: útvonalszabályok (lásd Biztonság).
  - `runtime`: a Flatpak, a rögzített skill, a CFA4 FFmpeg és a Python megkeresése és ellenőrzése.
  - `run`: kérelem → terv → futás → commit vagy rollback → provenance.

- **Hívási forma.** JSON-kérelem: `operation`, `inputs` (abszolút utak), `output`, `params` (camelCase kulcsok), `readRoots`, `workDir`, `timeoutSeconds`. A paraméterek egyenként, `--flag=érték` alakban kerülnek a szkripthez; shell nincs.
- **cfa4-cli.** `media-ops doctor | list | run '<json>'`; kilépési kód 0 = kész, 1 = sikertelen (visszaállítva), 2 = elutasítva (semmi nem futott).
- **Projektadat.** A crate nem ír a projektbe és a timeline-ba; az eredmény projektbe vétele külön, explicit motorparancs (későbbi fázis).
- **GPU.** Az adapter csak CPU-n kódol, mert a skill Linuxon nem használ NVENC/VA-API-t. A hardveres kódolás a natív motor és az útválasztó feladata marad.

## Első műveletkészlet (P0)

Az első kiadás kilenc műveletet enged a 42-ből; a többi csak külön döntéssel kerül a listára. A `proxy` a CFA4 saját útja marad (döntés: 2026-11-29): a skill keményen libx264-et kér, ami a CFA4 alapbuildjében nincs. A `look` csak `--no-timecode` kapcsolóval engedélyezett (a `drawtext` nincs a buildben). Az újrakódolás az alapbuilden csak ProRes (`export --preset prores`); az AV1 külön build-döntésre vár.

| Művelet | Szerep | Ír fájlt? | Megjegyzés |
|---|---|---|---|
| probe | elemzés | nem | kodek, VFR, HDR, hang |
| check | ellenőrzés | nem | szállítási spec (platform, LUFS, true peak, méret) |
| scenes | elemzés | csak EDL / kontaktlap | jelenet, ütem, highlight |
| cropdetect | elemzés | nem | fekete sávok |
| look | ellenőrzés | PNG kontaktlap | vizuális ellenőrzéshez |
| loudness | végrehajtás | igen (vagy csak mérés) | EBU R128 kétmenetes |
| cut | végrehajtás | igen | VFR-védelem, pontosságjelentés |
| silence | végrehajtás | igen + EDL / timemap | töltélékszó nélkül |
| export | végrehajtás | igen | platformprofilok |

**Kimarad az első körből:** `render` és `batch` (terveket, illetve mappákat hajtanak végre), minden `--transcribe` / `--model` / `--engine` / `--words` paraméter (ASR, modellletöltés), `--hw` (Linuxon üres), valamint a skill által kezelt `--overwrite`, `--plan`, `--json`, `--timeout` kapcsolók, amelyeket az adapter maga állít be.

## Biztonsági szabályok

A PLAN-001 6. fejezetének tíz szabálya így valósul meg; a skill belső ellenőrzése csak második védelmi vonal.

| Szabály | Megvalósítás |
|---|---|
| Nincs shell, csak engedélyezett művelet | Saját katalógus; a skill MCP-szervere és nyers `argv` formja nem használt; ismeretlen kulcs → elutasítás |
| Csak projekt- és munkakönyvtár | Bemenet: létező sima fájl a `readRoots` vagy `workDir` alatt; kimenet: új fájl közvetlenül a `workDir`-ben |
| Symlink, `..`, URL tiltva | Csak abszolút út; kanonikus alak = megadott alak; `-`-szal kezdődő vagy vezérlőkarakteres név tiltva |
| Forrás írásvédett | Teljes SHA-256 minden bemenetről (plusz méret és mtime) előtte és utána; eltérés → nincs commit (AC-03) |
| Részleges kimenet nem végleges | Rejtett staging név; siker esetén `hard_link` a végleges névre (nem ír felül), különben törlés (AC-15) |
| CPU/GPU korlát | Időkorlát (alap 30 perc, max. 6 óra); CPU-only; CPU-magok: alapértelmezésben 8 mag (a CFA4 minimális hardverkövetelménye), futáskor a tényleges hardverhez igazítva (észlelt magszám, cgroup-kvóta); memóriakorlát a gépben lévő memória alapján (minimum 16 GB, ajánlott 32 GB) |
| Hálózat tiltva | Az engedélyezőlistán nincs hálózatot igénylő paraméter, és URL nem lehet bemenet. Flatpakban a sandbox sem kap hálózatot; a többi csomagban az engedélyezőlista és az adapterfolyam cfa4-sandbox profilja (Landlock + seccomp, hálózat nélkül) a védelem, külön hálózati névtér és AppArmor-profil nem kell |
| Megszakítható, naplózható | Saját folyamatcsoport, megszakításkor az egész csoport leáll (FFmpeg-gyermekekkel) |
| Host nem sérül | Tiszta környezet (`PATH` első eleme a CFA4 FFmpeg), privát HOME/TMPDIR; a rendszer FFmpeg-je és Pythonja érintetlen |

**Provenance** minden futásról: művelet, skill-verzió és commit, FFmpeg/ffprobe verzió, paraméterhash, a bemenetek teljes SHA-256-ja, kimenet mérete és teljes SHA-256-ja, időtartam.

## Csomagolás

**Halasztva (2026-10-31):** az alkalmazás nagy része még nem kész, ezért a terjesztési csomagokkal most nem foglalkozunk. Ez a fejezet a későbbi célállapotot rögzíti; addig a fejlesztés és a tesztek a fejlesztői telepítéssel futnak.

A skill és a CFA4 FFmpeg minden terjesztett csomagba bekerül, mindenhol ugyanarra a viszonylagos helyre, így az adapter egyetlen szabállyal találja meg őket: a `cfa4-cli` bináris mellől (`../share/cfa4/ffmpeg-skill`, `../lib/cfa4/ffmpeg/bin`).

| Csomag | ffmpeg-skill 2.22.1 | CFA4 FFmpeg 9.1 | Python | Hálózati védelem |
|---|---|---|---|---|
| .deb | `/usr/share/cfa4/ffmpeg-skill/2.22.1` | `/opt/cfa4/ffmpeg/bin` (ADR 0005) | rendszer `python3` (`Depends`) | engedélyezőlista |
| AppImage | `$APPDIR/usr/share/cfa4/ffmpeg-skill/2.22.1` | `$APPDIR/usr/lib/cfa4/ffmpeg/bin` | host `python3` | engedélyezőlista |
| Flatpak | `/app/share/cfa4/ffmpeg-skill/2.22.1` | `/app/lib/cfa4/ffmpeg/bin` | runtime `python3` | sandbox: nincs hálózat |
| tarball (teszt) | `<prefix>/share/cfa4/ffmpeg-skill/2.22.1` | `<prefix>/lib/cfa4/ffmpeg/bin` | host `python3` | engedélyezőlista |

- **Skill-tartalom:** csak `scripts/`, `LICENSE`, `package.json` és egy `CFA4-PIN` fájl (verzió, commit). MCP-szerver, telepítő és demók nem kerülnek be. A skill csak a Python standard könyvtárát használja, pip és venv nem kell.
- **FFmpeg-build:** a CFA4 saját FFmpeg-je (ADR 0005), az adapter nem hoz külön buildet; `--enable-gpl --enable-version3`, nonfree és x264/x265 nélkül (ADR 0005, #57), VA-API-val. Egy build kerül mind a négy csomagba; a rendszer FFmpeg-jét sosem cseréli.
- **Érintett fájlok:** `packaging/linux/package.sh` (stage), `nfpm.yaml` (.deb, `Depends: python3`), az AppImage-lépés, a két Flatpak-manifest és a `packaging/linux/test_install.py`.
- **Fejlesztés:** egy sudo nélküli szkript (`scripts/dev/install-ffmpeg-skill.sh`) ugyanezt a pint telepíti a felhasználói adatkönyvtárba.
- **x264/x265 hiánya:** az elemzés, a stream copy vágás és az AV1/ProRes kódolás működik; H.264/HEVC újrakódolás nem lesz, ezt a korlátot elfogadtuk (2026-10-31). A `doctor` műveletenként jelzi, mi használható.
- **Licenc:** a skill MIT; a `LICENSE` minden csomagban vele megy, és bejegyzés kerül a `docs/licensing.md` nyilvántartásába (külső folyamat, kódmásolás nincs).

## Python-kezelés

A Python-függőségeket a CFA4 egyetlen, közös módon kezeli; az ffmpeg-skill ehhez igazodik, saját Python-kezelést nem hoz (döntés: 2026-10-31).

- **Biztos célverzió:** az Ubuntu 26.04 alapértelmezett `python3`-ja. A pontos verziószámot az F0 rögzíti; minden más verzió csak külön döntéssel kerül a támogatottak közé.
- **Közös mechanizmus:** a meglévő `pyproject.toml` (`requires-python`) és a hash-szel rögzített `requirements/linux-amd64.txt`, amit a `python/tests/test_python_lock.py` ellenőriz; pip + venv, conda/mamba nélkül.
- **ffmpeg-skill:** csak a standard könyvtárat használja, így nem ad új bejegyzést a lockfájlhoz. A 2.x ág Python 3.9-től, a 3.0 3.10-től fut, az Ubuntu 26.04 alapértelmezettje mindkettőbe belefér.
- **Ellenőrzés:** a CI az Ubuntu 26.04 alapértelmezett Pythonán futtatja az adapter tesztjeit. Jelenleg a dokumentáció szerint a CI 3.13-at használ, a `pyproject.toml` pedig 3.12-től enged; ezt az F0-ban az Ubuntu 26.04 verziójához kell igazítani.

## Verziókezelés és negyedéves frissítés

A skill egy tagre és commitra rögzített; automatikus upstream-frissítés nincs, a felülvizsgálat háromhavonta esedékes.

- **Jelenlegi pin:** 2.22.1, `8b6c30528d70b262d8211c6ad0cf88b0de93d8c2`, rögzítve 2026-10-30. A `--timemap` miatt legalább 2.22.x kell.
- **Következő felülvizsgálat:** 2027-01-30, utána 3 havonta. A `doctor` a határidő után `pinReviewDue: true`-t jelez.
- **Frissítési lépések:**
  1. Új tag kiválasztása a CHANGELOG alapján (main soha).
  2. Szerződésdiff: az engedélyezett műveletek minden kapcsolója létezik-e még az új `contract --json` szerint (automatikus teszt).
  3. Regressziós készlet futtatása a Flatpakban.
  4. Pin és felülvizsgálati dátum frissítése egy PR-ban.

- **3.0 figyelmeztetés:** a 3.0 elhagyja a Python 3.9-et és az FFmpeg 5.x-et; a CFA4-et ez nem érinti (runtime-Python és FFmpeg 9.1), de a 3.0 nagyverzió, külön döntést igényel.

## Fázisok és kapuk

Minden fázis külön PR (docs/coordination.md: egy PR = egy téma), és csak az előző kapu teljesülése után indul.

| Fázis | Tartalom | Kilépési feltétel |
|---|---|---|
| F0 | Átfedési mátrix: 42 eszköz × CFA4-modul × EXISTS/PARTIAL/MISSING/UNVERIFIED × döntés (natív / adapter / elhagyva); időkeret 1 hét | Gazda jóváhagyja a mátrixot és a P0 listát |
| F1 | `cfa4-media-ops` crate: katalógus, útvonalszabályok, kérelemformátum | Egységtesztek; `cargo xtask ci` zöld; AC-02 |
| F2 | Futó: tiszta környezet, folyamatcsoport, megszakítás, commit/rollback, provenance; `cfa4-cli media-ops` | **AC-03, AC-10, AC-15** integrációs teszttel; valós futás a rögzített skillel |
| F3 | Halasztva az alkalmazás kiadás-közeli állapotáig: csomagolás mind a négy formátumba (FFmpeg 9.1, skill), licencnyilvántartás | Mind a négy csomag épül; `doctor` mindegyikben `ok`; hálózati védelem igazolva; AC-01, AC-08, AC-13 |
| F4 | Qt6 panel (Media Operations, Job Monitor) a `cfa4-cli` folyamaton át | AC-09; a GUI ütemezése nem változik |
| F5 | További műveletek (P1) egyenként, mérés alapján | Műveletenként teszt + szerződésdiff |
| F6 | Regressziós és biztonsági készlet bővítése | AC-04–AC-06 (a projekt kézbesítési profiljának toleranciáival), AC-11, AC-12, AC-14 |
| F7 | Kiadási kapu | `cfa4-full-validation` zöld; gazdai jóváhagyás |

Az AC-07 (CUDA/NVENC) az adapterre nem vonatkozik; a natív motor saját tesztmátrixában marad.

## Kockázatok és nyitott kérdések

A legnagyobb kockázat a Flatpak-build és az x264 hiánya; ezeket az F3 előtt el kell dönteni.

- [ ] Halasztva – **Flatpak-csomagolás zárolva:** a `flatpak-bundle.sh` jelenleg védjegy-/alkalmazás-felülvizsgálatig blokkolt. Az F3 csak a feloldás után zárható le.
- [x] **H.264/HEVC újrakódolás:** x264/x265 nélkül a cut/silence/export újrakódoló ága AV1 vagy ProRes kimenetre korlátozódik. Döntés (2026-10-31): a korlátot elfogadjuk.
- [ ] Halasztva – **Python ****minden csomag****ban:** a .deb függőségként kéri a `python3`-at, az AppImage és a tarball a host Pythonára támaszkodik; a Flatpaknál ellenőrizni kell, hogy az org.freedesktop.Platform 25.08 tartalmaz-e `python3`-at, ha nem, külön modul kell.
  - [x] **Hálózati névtér Flatpakon kívül:** az Ubuntu 24.04 óta AppArmor korlátozza a nem privilegizált user namespace-eket. Döntés (2026-10-31): elég az engedélyezőlista, saját AppArmor-profil nem kell.

- [x] **FFmpeg**** ****forrás****a:** tisztázva (2026-10-31) – az adapter a CFA4 saját FFmpeg-jét használja (ADR 0005), külön FFmpeg-buildet vagy -forrást nem hoz.
- [x] **Erőforrás-korlát:** eldőlt (2026-10-31). CPU: alapból 8 mag (a CFA4 minimális hardverkövetelménye), futáskor a tényleges géphez igazítva (észlelt magszám, cgroup-kvóta). A skill nem ad szálszám-paramétert, ezért a korlát CPU-affinitással kerül a folyamatcsoportra (az FFmpeg-gyermekek öröklik). Memória: a korlátot az adott gépben lévő memória alapján kell meghatározni, futáskor mérve (fizikai RAM és az esetleges cgroup-korlát); a minimum 16 GB, az ajánlott 32 GB (2026-11-07). A minimális hardverkövetelmény a repóban létezik (ADR 0006, CFA4-ADAPTIVE-CAPABILITY-001), ezért az adapter erre hivatkozik, nem új dokumentumot kér; a részleteket lásd az „Ellentmondások rendezése” fejezetben.
- [x] **Hash-stratégia:** döntés (2026-10-31): teljes SHA-256 minden bemenetről.
- [x] **Toleranciák:** eldőlt (2026-10-31): a hang- és a képminőségi tolerancia is **a projekt beállítása** az alkalmazásban, mert más az elvárt minőség egy TikTok-videónál, egy DVD-nél és egy mozifilmnél. A projekt kézbesítési profilja adja a célértékeket: hangnál LUFS, true peak, LRA; képnél vágási pontosság (a `cut` `tolerance` értéke), A/V-szinkron megengedett eltérése, felbontás, bitráta és minőségi mérőszám küszöbe. A skill platformlistájában DVD- és mozis profil nincs, ezeket a CFA4 profilrendszerének kell adnia. Profiltól független, fix szabály marad: a forrás nem változhat (AC-03), stream nem veszhet el, és nem lehet nem tervezett időbélyeg-eltérés.
- [ ] **Támogatott Python-verziók köre:** rendezve (2026-11-29): a repo meglévő szabálya az irányadó (pyproject.toml: requires-python ≥ 3.12, a CI 3.13-on fut) és az Ubuntu 26.04 alapértelmezettje. A skill csak a standard könyvtárat használja, ezért az adapter nem szűkít; az F0 a szerződés-snapshot tesztet a CI-Pythonon és a 26.04 alapértelmezettjén futtatja.

## Ellentmondások rendezése és hiányosságok pótlása (2026-11-29)

A végleges 1.1-es tervet összevetettem az értékeléssel és a CFA4 repó `main` ágával (`dfe360329`). Kód nem készült, a repóhoz nem nyúlt senki. A már meghozott döntéseid nem változtak, kivéve az 1. pont (memória), amelynél egy későbbi döntésed felülírja a korábbit; ezt kérlek erősítsd meg.

### Ellentmondások

| # | Ellentmondás | Rendezés |
|---|---|---|
| 1 | **Memória-minimum.** A terv a 2026-10-31-i szavad alapján 32 GB-ot írt minimumnak; a repóban a 2026-11-07-i döntésed szerint a RAM minimuma 16 GB, az ajánlott 32 GB (ADR 0006, CFA4-ADAPTIVE-CAPABILITY-001). | A későbbi döntés az irányadó: minimum 16 GB, ajánlott 32 GB. Az adapter memóriakorlátja a gépben lévő memóriából számolódik (két tesztprofil: 16 és 32 GB). **Megerősítésre vár.** |
| 2 | **„Nincs dokumentált minimális hardverkövetelmény.”** A repóban van: 8 mag, NVIDIA 12 GB VRAM, RAM 16/32 GB. | A teendő megszűnik: az adapter erre hivatkozik, nem újat ír. Egy apróság a repóban: az ADR 0006 mérési forgatókönyve „4 mag/8 szál vagy 8 mag”, ez nem követelmény; a 8 mag marad a minimum. A `run-minspec.sh` szkriptet a doksik említik, de a `scripts/dev` alatt nem találtam, ez ellenőrizendő. |
| 3 | **FFmpeg-verzió.** A terv 9.0.2-t írt; a repó a CFA4-FFMPEG-9.1-001 szerint 9.1-re állt (`packaging/ffmpeg-version.env`, minimum 9.1, útvonal `/opt/cfa4/ffmpeg-9.1`). | A tervben a 9.0.2 hivatkozások javítva. A szabály: a verziószám egyetlen forrása a `packaging/ffmpeg-version.env`; az adapter ebből és a `CFA4_FFMPEG_MIN_VERSION`-ből értelmezi a `doctor --json` kimenetét, számot nem ír be. Ide értendő: az ffmpeg-skill upstream CI-ja Linuxon csak a 5.1.1 és 6.1 verziót futtatja, a 9.x-et csak Windowson; ezért az F0 szerződés-tesztje a 9.1-es CFA4-buildre is lefut (a 10 engedélyezett művelet kimenetének összevetése az orakulummal). |
| 4 | **Védelem: „az engedélyezőlista elég” vs. CFA4-SECURITY-001** (D2–D5: külön folyamat, Landlock + seccomp, a médiafolyamat soha nem kap hálózatot, alapból szigorú). | Nincs valódi ütközés az AppArmorral és a hálózati névtérrel kapcsolatban: a SECURITY D3 is csak a stúdióhoz kér AppArmor-profilt, a bubblewrap pedig nem része a rétegnek. A rés más: az „engedélyezőlista a védelem” gyengébb a D4-nél. Rendezés: az adapterfolyam saját `cfa4-sandbox` profilt kap (Landlock + seccomp): olvas csak a jóváhagyott bemenetet, a skill könyvtárát és a CFA4 FFmpeg-jét, ír csak a staging mappába, hálózata nincs, programot csak a rögzített binárisokat indíthatja (python3, ffmpeg, ffprobe). Ez külön profil, mert a `cfa4-media-host` „nem indít programot” szabályával az adapter nem működne. Ha a Landlock hiányzik, az adapter nem indul (D4), a szerkesztő igen. |
| 5 | **H.264/HEVC: „nincs x264/x265” vs. a repó ****`--restricted`**** buildje**, amely x264/x265-öt is tartalmaz. | A döntésed (AV1/ProRes az alapbuildben) érvényes marad. Kiegészítés: ha a felhasználó a restricted extrákat is telepíti, a `doctor` jelzi, hogy a H.264/HEVC újrakódolás elérhető. Külön döntést igényel, hogy ezt engedélyezzük-e az adapterben (lent). |
| 6 | **Python: „gyértékű kezelés” és „hiány verzió”.** A skill csak a standard könyvtárat használja, ezért a hash-rögzített pip-szabály rá üres. | Lezárva: a CFA4 meglévő szabálya (`requires-python ≥ 3.12`, a CI 3.13-on fut) és az Ubuntu 26.04 alapértelmezettje; ennyin túl nem támogatunk továbbit. Csak akkor lesz rögzített függőség, ha az ASR-modul bejön. |
| 7 | **A cím „Linux/Flatpak”**, a tartalom minden csomagot ír. | A cím javítva: „Linux megvalósítási terv”. |

### Hiányosságok és megoldás

| Hiányosság | Javasolt megoldás | Donor / forrás | Ellenőrzött |
|---|---|---|---|
| Folyamatcsoport leállítása (megszakítás) | Az adapter új folyamatcsoportban indul, megszakításkor a csoportot állítjuk le, a félkész kimenetet a staging törli. A `killpg` `unsafe`-et igényel, ez csak a `crates/platform`-ban lehet; ezért vagy ott térünk rá, vagy biztonságos csomagot használunk. | `process-wrap` (watchexec, Apache-2.0 vagy MIT, a command-group utódja, `ProcessGroup::leader()`) | Az README-t olvastam; hogy a fa leállítását külön adja-e, az F0-ban kell megnézni; `cargo deny` nélkül nem kerülhet be |
| CPU- és memóriakorlát | CPU: a rögzített 8 magból és az észlelt gépből a kisebbik, CPU-affinitással a folyamatcsoportra. Memória: a gép RAM-jának és a cgroup-korlátnak a kisebbikéből a CFA4 saját részét levonva; megvalósítása `systemd-run --user --scope` `MemoryMax`-szal, tartaléként a folyamatcsoport RSS-ének figyelése és a leállítás a küszöbön. | systemd cgroup-v2 vezérlés | **Nem ellenőrizve:** a systemd alapból nem minden vezérlőt delegál a felhasználói példánynak (a cpuset különösen), ezért az F0 méri Ubuntu 26.04-en |
| ASR / töltékszó-eltávolítás modellje | Opcionális, alapból kikapcsolt P1. A modell csomagolva vagy a `cfa4-fetch` folyamaton át, rögzített hash-sel kerül a gépre; az adapter hálózat nélkül fut. A modellformátumnak a SECURITY D7 szerint betöltéskor nem szabad kódot futtatnia. | whisper.cpp (MIT) mint jelölt | **Nem ellenőrizve:** a licencet és a modellformátumot az F0 igazolja |
| Hálózat az ASR-hez | A letöltést mindig a `cfa4-fetch` végzi (SECURITY D5), látható forrással | CFA4-SECURITY-001 D5 | Repó |
| Hash-költség | A teljes SHA-256 döntés marad; a `sha2` már a workspace függősége, úgy nem kell új crate. Gyorsítótár csak megjelenítésre lehet, az AC-03 bizonyítására soha. A sebesség (GB/s) a referenciagépen mérendő. | `sha2` 0.11 | Repó (Cargo.toml) |
| Teljesítménykövetelmény | Ugyanaz a mérce, mint a SECURITY D2: az adapteren át futtatott művelet legfeljebb 5%-kal lehet lassabb, mint ugyanaz közvetlen FFmpeg-hívással; az indítási késleltetést az F0 méri és rögzíti. | CFA4-SECURITY-001 D2 | Repó |
| Licenc-nyilvántartás | A skill MIT, a CFA4 GPL-3.0-or-later: a közös használat érvényes, de fejléccel és `docs/licensing.md` §3, §5 szerinti regiszterbejegyzéssel, a rögzített commit (`8b6c305`) megnevezésével. | CLAUDE.md, docs/licensing.md | CLAUDE.md |
| Hibakezelés (never crash) | Az adapter kimenete rosszindulatú bemenetnek számít: méret- és mélységkorlát a JSON-ra, `error.kind` értékek a CFA4 hibamodelljére képezve, hibára nem összeomlás, hanem hibaeredmény. | AGENTS.md §0 | CLAUDE.md |
| Erőforrás-verseny a GUI-val | Az adapter-feladatok a CFA4 meglévő erőforrás-foglalóján át futnak, nem mellette; a foglaló részleteit az F0 olvassa ki a megvalósításból. | CFA4-DEV-OPENSET-LLM-002, ACS | Csak említés a doksikban |

### Amit kérek eldönteni

1. **Memória:** a 16 GB minimum / 32 GB ajánlott legyen az irányadó (javaslom), vagy marad a 32 GB-os minimum?
2. **H.264/HEVC:** ha a restricted extrák telepítve vannak, engedélyezzük-e az adapter új­rakódoló ágát? Javaslom: igen, de csak a `doctor` jelzése alapján, alapból kikapcsolva.

A terv végrehajtása továbbra is csak a működő AI-réteg után indul. Ha a tervet a repó `docs/plans/` mappájába is be akarod vinni, az PR-t jelent; ezt csak kérésre csinálom.


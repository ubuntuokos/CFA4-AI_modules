# CFA4-FFMPEG-SKILL-F0 – Első F0-jelentés (skill-oldali tények és mérések)

**Dátum:** 2026-11-29
**Projekt:** a [CFA4 FFmpeg Skill – Linux megvalósítási terv 1.1 (végleges)](https://claude.ai/artifact/KxRgRTE8kjy6QKPgYdZ8Ts) F0 fázisa
**Állapot:** az F0 **első fele és a futtatás a CFA4 9.1-es FFmpegjével (7. fejezet)**; a tulajdonos 2026-11-29-én a tervet jóváhagyta és a fejlesztést elindította. Nincs kód, nincs crate, nincs viselkedésváltozás.
**Kapcsolódik:** [ADR 0005](../adr/ADR-0005-media-backends.md), [`CFA4-SECURITY-001.md`](CFA4-SECURITY-001.md), [`CFA4-FFMPEG-9.1-001.md`](CFA4-FFMPEG-9.1-001.md), [`reference-machine.md`](../development/reference-machine.md)

## 1. Mit ad ez a jelentés, és mit nem

A terv F0-ja a skill-oldali tényeket, a CFA4-oldali átfedést és a mérésket rögzíti. Ez a jelentés a rögzített változat szerződéséből kiolvasható tényeket, a mátrix skill-oldali oszlopait, három mérést és (7. fejezet) a 10 első körös művelet tényleges futtatását adja a CFA4 saját 9.1-es FFmpegjével. **A CFA4-oldali EXISTS/PARTIAL/MISSING besorolás még nincs kész**: minden sor `UNVERIFIED`, és ez nem jelent hiányt (a terv UNVERIFIED ≠ MISSING szabálya). Az F1 nem indul el, amíg a 10 első körös művelet CFA4-oldali oszlopa ki nincs töltve.

## 2. Rögzített alapok

| Tétel | Érték |
|---|---|
| Skill | `kajisho5/ffmpeg-skill` 2.22.1, commit `8b6c30528d70b262d8211c6ad0cf88b0de93d8c2`, licenc MIT |
| Szerződés | `python3 scripts/_contract.py --json --static`: 42 eszköz, `contract_version` 1.0, 806 219 bájt, **SHA-256 `5e45e84551b26d56a7de178551fabe0ef126468ffc35aff7923c2d8077fdb2f7`** (kétszer futtatva azonos, tehát determinisztikus) |
| Támogatott futtatókörnyezet (a szerződés szerint) | FFmpeg 6.1+, Python 3.10+ (3.9 és FFmpeg 5.x elavult), csak a Python standard könyvtára |
| CFA4 oldalon | `requires-python ≥ 3.12`; az FFmpeg verziója a `packaging/ffmpeg-version.env`-ben (ma 9.1) |

A snapshotot az `--static` kapcsolóval kell készíteni; a kapcsoló nélküli kimenet a gép felismert képességeit is tartalmazza, ezért gépenként más.

## 3. Megállapítások, amelyek a tervet érintik

1. **A `python3 -I` (izolált mód) nem használható.** A szkriptek a saját könyvtárukat a `sys.path`-ból töltik (`from _common.probe import …`); `-I` mellett `ModuleNotFoundError: No module named '_common'`. Az adapter tehát `python3 -B -s <skill>/scripts/<tool>.py` formában indul (`-s`: nincs felhasználói site-könyvtár), és a védelmet a sandboxnak kell adnia: a skill könyvtára csak olvasható (Landlock), a munkakönyvtár a staging, `PYTHONPATH`, `PYTHONSTARTUP` és a környezet többi része törölve. A terv „tisztított környezet” pontja ezzel konkrét lett.
2. **A `--dry-run` nem jelent „semmi nem fut”.** 10 eszköznél az FFmpeg a dry-run alatt is lefut elemzésre (`analysis_only`): `check`, `cropdetect`, `loudness`, `multicam`, `overlay`, `report`, `scenes`, `silence`, `stabilize`, `sync`. Az erőforráskorlát, az időkorlát és a sandbox ezekre is vonatkozik, és a futás a bemenetet olvassa.
3. **A `verify` eszköz dry-run kapcsolója hamis ígéret**: a szerződés szerint „a kapcsoló elfogadott, de a lépések lefutnak és kimenetet írnak”. Az engedélyezőlistában nincs ott (és nem is kerülhet be a dry-run védelem mögé).
4. **Hálózat.** A skill szkriptjei és az MCP-szerver nem importálnak `urllib`, `socket`, `http.client` vagy `requests` modult (a rögzített commit `scripts/` és `mcp/` fájljain `grep`). A hálózati hozzáférés egyetlen forrása a külön telepítendő beszédfelismerő motor modelljének letöltése. Ez megerősíti a terv „nincs ASR a hálózat nélküli adapterben” döntését.
5. **A `doctor` kimenete használható, de a figyelmeztetései a stderr-re mennek**, a JSON a stdoutra. Az adapternek mindkettőt kezelnie kell, és a figyelmeztetést (pl. ismert FFmpeg-sebezhetőség, a rendszer 6.1.1-es FFmpegjénél a CVE-2026-8461 figyelmeztetés) a provenance-be kell írnia. A CFA4 9.1-es buildjével futtatott `doctor` eredménye a 7. fejezetben van.
6. **FFmpeg 9.x az upstream Linux-tesztben nincs** (az értékelés megállapítása), ezért a szerződés-tesztnek a CFA4 9.1-es buildjén is le kell futnia az F2 kilépése előtt.

## 4. Mérések (felhős munkamenet, NEM a referenciagép)

| Mérés | Eredmény | Korlát |
|---|---|---|
| SHA-256 sebesség (AC-03 költsége) | `sha256sum` 1 GiB-on 0,77 s ≈ 1,3 GB/s (4 vCPU, SHA-NI jelen van) | felhős gép; a becslés 50 GB-ra ≈ 40 s, de a referenciagépen kell mérni, lemezzel együtt |
| Python-verziók a mérőgépen | 3.11, 3.12, 3.13; a szerződés és a `doctor` 3.13-on lefutott | nem Ubuntu 26.04 alapértelmezett Python |
| Landlock és cgroup v2 | **nem mérhető**: nincs `/sys/kernel/security/lsm`, nincs cgroup v2 vezérlőlista | a Landlock-profil és a `systemd-run --user --scope` próbája az Ubuntu 26.04-es referenciagépre vár; sor a [`deferred-physical-tests.md`](../development/deferred-physical-tests.md)-ben |

## 5. Mátrix (skill-oldal kész, CFA4-oldal UNVERIFIED)

A „döntés” oszlop a jóváhagyott terv 10 műveletes engedélyezőlistáját követi; a többi 32 eszköz későbbi döntésre vár vagy kimarad.

| Eszköz | Szerep (szerződés) | Dry-run módja | Döntés | CFA4-oldal |
|---|---|---|---|---|
| `audio` | execution | none | később / kimarad | UNVERIFIED |
| `background` | execution | none | később / kimarad | UNVERIFIED |
| `batch` | execution | none | később / kimarad | UNVERIFIED |
| `broll` | execution | none | később / kimarad | UNVERIFIED |
| `caption` | execution | none | később / kimarad | UNVERIFIED |
| `check` | verification | analysis_only | első kör (adapter) | UNVERIFIED |
| `color` | execution | none | később / kimarad | UNVERIFIED |
| `crop` | execution | none | később / kimarad | UNVERIFIED |
| `cropdetect` | analysis | analysis_only | első kör (adapter) | UNVERIFIED |
| `cut` | execution | none | első kör (adapter) | UNVERIFIED |
| `deinterlace` | execution | none | később / kimarad | UNVERIFIED |
| `denoise` | execution | none | később / kimarad | UNVERIFIED |
| `export` | execution | none | első kör (adapter) | UNVERIFIED |
| `fit` | execution | none | később / kimarad | UNVERIFIED |
| `freeze` | execution | none | később / kimarad | UNVERIFIED |
| `graphics` | execution | none | később / kimarad | UNVERIFIED |
| `grid` | execution | none | később / kimarad | UNVERIFIED |
| `insert` | execution | none | később / kimarad | UNVERIFIED |
| `join` | execution | none | később / kimarad | UNVERIFIED |
| `look` | verification | none | első kör (adapter) | UNVERIFIED |
| `loop` | execution | none | később / kimarad | UNVERIFIED |
| `loudness` | analysis_and_execution | analysis_only | első kör (adapter) | UNVERIFIED |
| `metadata` | execution | none | később / kimarad | UNVERIFIED |
| `multicam` | execution | analysis_only | később / kimarad | UNVERIFIED |
| `overlay` | execution | analysis_only | később / kimarad | UNVERIFIED |
| `pad` | execution | none | később / kimarad | UNVERIFIED |
| `probe` | analysis | none | első kör (adapter) | UNVERIFIED |
| `proxy` | execution | none | első kör (adapter) | UNVERIFIED |
| `redact` | execution | none | később / kimarad | UNVERIFIED |
| `render` | execution | none | később / kimarad | UNVERIFIED |
| `report` | verification | analysis_only | később / kimarad | UNVERIFIED |
| `reverse` | execution | none | később / kimarad | UNVERIFIED |
| `scenes` | analysis | analysis_only | első kör (adapter) | UNVERIFIED |
| `sequence` | execution | none | később / kimarad | UNVERIFIED |
| `silence` | analysis_and_execution | analysis_only | első kör (adapter) | UNVERIFIED |
| `speedramp` | execution | none | később / kimarad | UNVERIFIED |
| `sphere` | execution | none | később / kimarad | UNVERIFIED |
| `stabilize` | execution | analysis_only | később / kimarad | UNVERIFIED |
| `straighten` | execution | none | később / kimarad | UNVERIFIED |
| `sync` | analysis_and_execution | analysis_only | később / kimarad | UNVERIFIED |
| `verify` | verification | **nem támogatott** | később / kimarad | UNVERIFIED |
| `waveform` | execution | none | később / kimarad | UNVERIFIED |

## 6. Az F0 hátralévő része

1. A 10 első körös művelet CFA4-oldali besorolása (EXISTS / PARTIAL / MISSING) kódolvasással és a meglévő parancsok (`audio.silence`, `audio.loudness`, `edit.cut`, `export.presets.export` stb.) összevetésével.
2. ~~A szerződés-teszt, a `doctor` és a 10 művelet futtatása a CFA4 9.1-es FFmpegjével.~~ Megtörtént, lásd a 7. fejezetet; az Ubuntu 26.04-es prebuilt archívumon még meg kell ismételni.
3. Landlock-profil és erőforráskorlát próbája Ubuntu 26.04-en a referenciagépen (halasztott fizikai teszt).
4. A „kodekkapuk” tesztazonosítói, a hibakód-leképezés és a `process-wrap` crate, valamint a whisper.cpp ellenőrzése (licenc, modellformátum a SECURITY D7 szerint).
5. A CFA4-oldali oszlop kitöltése után a mátrix `UNVERIFIED` sorai megszűnnek; az F1 ezután indul.

## 7. Futtatás a CFA4 9.1-es FFmpegjével

**Körülmények.** A `scripts/dev/fetch-ffmpeg.sh` által telepített `ffmpeg-9.1-cfa4-1` alapbuild (SHA-256 ellenőrizve; Ubuntu **24.04**-es archívum, mert a felhős konténer 24.04; a 26.04-es archívum nem futott), a `PATH` elején `/opt/cfa4/ffmpeg-9.1/bin`. Python 3.13.17, a skill `-I` nélkül (3. fejezet, 1. pont). Mérőanyag: 6 s, 640×360, FFV1 + PCM `mkv`, 1,5 s némasággal. Minden művelet 0,1–0,9 s alatt lefutott; ez smoke-teszt, nem teljesítménymérés.

| Művelet | Eredmény | Megjegyzés |
|---|---|---|
| `probe` | működik | |
| `scenes` | működik | |
| `silence --list` | működik | 1 némaság, 2 megtartott tartomány (4,89 s a 6,00 s-ból) |
| `loudness` | működik | két menet; mért −22,1 LUFS, −17,5 dBTP, LRA 2,4 LU |
| `cropdetect` | működik | |
| `cut` (stream copy) | működik | `-c copy -avoid_negative_ts make_zero` |
| `export --preset prores` | működik | ProRes 422 HQ, PCM |
| `check` | működik | a mérőanyagra `failed` / `verification` (az FFV1 nem felel meg a YouTube-specnek), vagyis a hibajelzés helyes |
| `look` | **alapból bukik** | `No such filter: 'drawtext'`; `--no-timecode` mellett működik |
| `proxy` | **bukik** | kemény `libx264` (és `-x264-params`) követelmény |
| `export --preset youtube-av1` | **bukik** (`missing_tool`) | se `libsvtav1`, se `libaom-av1` a buildben |

**Megállapítások.**

1. **A `PATH`-kényszerítés működik**: a `doctor` az `ffmpeg_source: "path"` mezővel a `/opt/cfa4/ffmpeg-9.1/bin/ffmpeg`-et jelentette. Az adapter minden futás előtt ellenőrizze, hogy az `ffmpeg_path` a CFA4 előtagjával kezdődik (ezt a provenance is rögzíti).
2. **A `doctor` `ok` értéke hamis az alapbuilden** (`ok: false`): hiányzik a kötelező `encoder:libx264`, valamint a `drawtext`, `subtitles`, `vidstabdetect`, `vidstabtransform` szűrő; opcionálisként hiányzik a `libsvtav1`, `libx265`, `libvorbis`, `zscale`, `ass` és a beszédfelismerők. Az adapter eszközönkénti `usable` értéket használjon, ne az `ok`-ot (a skill README-je is ezt mondja).
3. **A `doctor` `usable` értéke a `look` eszköznél félrevezet**: `yes`, mégis az alapértelmezett futás `drawtext` híján elbukik. Az adapter a `look`-ot csak `--no-timecode` kapcsolóval engedélyezze, vagy külön képességpróbát végezzen.
4. **Ellentmondás a tervvel: AV1 nincs.** A terv „újrakódolás csak AV1-re vagy ProRes-re” döntése az alapbuild miatt csak ProRes-re igaz. Az alapbuildben nincs szoftveres AV1-kódoló (csak hardveres: `av1_nvenc`, `av1_qsv`, `av1_amf`, `av1_vaapi`, amelyeket a skill nem használ), ezért az adapteren át csak a ProRes (`prores_ks`) elérhető, a `proxy` pedig nem használható.
5. **Következmény a 10 műveletes engedélyezőlistára** az alapbuilden: 8 működik (a `look` kapcsolóval), a `proxy` nem, az `export` csak ProRes-szel.

**Döntést igénylő pontok** (a terv módosítása a tulajdonos jóváhagyásáig nem történik meg, [`coordination.md`](../coordination.md) §2.10):

- A) A `proxy` kerüljön ki az adapter első köréből; a proxy a CFA4 saját útja marad (a motorban már vannak ProRes Proxy előbeállítások). Ezzel az engedélyezőlista 9 műveletes.
- B) Az AV1: vagy elfogadjuk, hogy az adapter első köre ProRes-only, vagy a CFA4 FFmpeg-build kap szoftveres AV1-kódolót (SVT-AV1) a [`CFA4-FFMPEG-9.1-001`](CFA4-FFMPEG-9.1-001.md) projektben. Ez külön projekt és külön döntés; licencét az ADR 0005 szerint előbb ellenőrizni kell.

# A CFA4 FFmpeg: hol érhető el és hogyan használd

Ez a dokumentum az **egyetlen hely**, ahol le van írva, honnan tölti le minden CFA4-projekt az előre fordított
FFmpeg-et. A build nem fut újra minden munkamenetben: az archívumok egyszer készülnek, és tartós, nyilvános
helyen vannak. (A háttérmotor szerepe: [ADR 0005](adr/ADR-0005-media-backends.md); a szabály: R5.2, R5.11 az
[`AGENTS.md`](../AGENTS.md)-ben.)

## Hol van

| Mi | Érték |
|---|---|
| Tartós otthon | GitHub Releases: <https://github.com/ubuntuokos/CFA--ffmpeg/releases> (`ubuntuokos/CFA--ffmpeg`, nyilvános, token nem kell) |
| Jelenlegi címke | `ffmpeg-9.1-cfa4-1` |
| Archívumok | `cfa4-ffmpeg-9.1-ubuntu24.04-x86_64.tar.xz`, `cfa4-ffmpeg-9.1-ubuntu26.04-x86_64.tar.xz`, mindegyik mellett `.sha256` |
| SHA-256, Ubuntu 24.04 | `9279d6abeab339108b5dcd23c67ae4f33d79cd8cb063390fed9052fecbb5cb0f` |
| SHA-256, Ubuntu 26.04 | `4206f9313d5b5758ef3df9cefb25516e96dbb8a58a9e862e472d4066dd53ef43` |
| Forrás | nem módosított upstream FFmpeg 9.1, `ffmpeg-9.1.tar.xz`, SHA-256 `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433` |
| Licenc | GPL-3.0-or-later, nincs nonfree, nincs x264/x265 |
| Telepítési hely | `/opt/cfa4/ffmpeg-9.1` (fix: a könyvtárak RUNPATH-ja ide mutat) |
| Gazdák | Ubuntu 26.04 (cél, CI, csomagolás) és 24.04 (felhős fejlesztői konténerek), Linux x86_64 |

A hash-ek **egyetlen** forrása a [`packaging/ffmpeg-version.env`](../packaging/ffmpeg-version.env)
(`CFA4_FFMPEG_PREBUILT_REPO`, `CFA4_FFMPEG_PREBUILT_TAG`, `CFA4_FFMPEG_PREBUILT_SHA256_UBUNTU_*`); ha ez a
táblázat eltér tőle, a `.env` fájl az érvényes. A régi `CFA4-video-editor/CinemaFundArchitecture4` tároló
kiadásai nem elérhetők, nem használjuk. A CFA4-editor saját `ffmpeg-9.1-cfa4-1` előkiadása történeti
másolat (bájtra azonos archívumokkal), nem forrás: ne hivatkozz rá (R5.11).

## Használat egy CFA4-projektben

```bash
scripts/dev/fetch-ffmpeg.sh        # 0: telepítve (vagy már ott van); 3: nincs prebuilt ehhez a géphez
```

A szkript a `.env` címkéjét és hash-ét használja: letölti az archívumot, ellenőrzi a SHA-256-ot, csak az
`ffmpeg-9.1/` mappát engedi kicsomagolni, majd lefuttatja az ellenőrzést (verzió, Vulkan shaderek, hiányzó
könyvtárak). Kilépési kód 3 esetén: `scripts/dev/build-ffmpeg.sh` (forrásból fordít, lassú).

## Használat más projektekből

Lásd a [CFA--ffmpeg README](https://github.com/ubuntuokos/CFA--ffmpeg#használat-más-projektekből)
„Használat más projektekből” szakaszát (`gh` és `curl` parancsok, `sha256sum -c`). Szabályok minden hivatkozó
projektre:

- **Rögzített címkére és hash-re** hivatkozz, soha nem a „latest”-re.
- Letöltés után mindig ellenőrizd a SHA-256-ot; eltérés esetén ne csomagold ki.
- Ne másold a hash-t szét a projektekben: olvasd a `packaging/ffmpeg-version.env`-ből, vagy a CFA--ffmpeg
  kiadásának `.sha256` fájlából.

## Új verzió vagy új build kiadása

1. Előbb a terv: új verzióhoz vagy buildhez a tulajdonos jóváhagyott terve kell
   ([`plans/CFA4-FFMPEG-9.1-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-FFMPEG-9.1-001.md) mintájára, R1.1); addig semmi nem változik.
2. Kiadott archívumot **soha nem cserélünk le**: változás esetén új címke (`ffmpeg-9.1-cfa4-2`,
   `ffmpeg-9.2-cfa4-1`).
3. A kiadást csak a CFA4-editorban lehet elkészíteni: ott a `packaging/ffmpeg-version.env`-ben állítsd be az új
   verziót/címkét, és ott futtasd a „CFA4 prebuilt FFmpeg” workflow-t (`.github/workflows/cfa4-ffmpeg-prebuilt.yml`;
   a build job csak a `ubuntuokos/CFA4-editor` tárolóban fut). A feltöltéshez kell a `CFA4_FFMPEG_RELEASE_TOKEN`
   titok (Contents: write a CFA--ffmpeg-n).
4. A sikeres kiadás után az itteni `packaging/ffmpeg-version.env`-be is vezesd át az új verziót és a címkét
   a CFA4-editor `.env`-jéből, a hash-eket pedig a CFA--ffmpeg kiadás `<archívum>.sha256` fájljaiból, és frissítsd a
   fenti táblázatot; csak így tölti le a `fetch-ffmpeg.sh` az új kiadást.
5. Azonos FFmpeg-verziójú új build (például `ffmpeg-9.1-cfa4-2`) esetén a `fetch-ffmpeg.sh` a már telepített
   `/opt/cfa4/ffmpeg-VERSION`-t elfogadja, és nem tölt le. Az új buildhez töröld a régit
   (`sudo rm -rf /opt/cfa4/ffmpeg-VERSION`), majd futtasd újra a `scripts/dev/fetch-ffmpeg.sh`-t.

# FFmpeg-forrás átállítás (R5.11) az AI_modules tárolóban – kis terv (2026-12-11)

**Állapot: ELDÖNTVE, JÓVÁHAGYVA** (István, 2026-12-11 20:07Z: „jóváhagyom és véglegesítsd, utána mehet a fejlesztés”). Főterv C9. A megvalósítás ebben a menetben indul; a terv változatlan tartalommal a `docs/plans/` alá is kerül (R1.14a). **Gazda: AI_modules** (`cmsg_01Ak1oBrwhYbUNiWiRFJPMDpKySYkcvV4F2etbxggw3T74`).

## 1. Irányadó forrás (nem nyitott kérdés, R5.11)
Az előre fordított FFmpeg egyetlen forrása a `ubuntuokos/CFA--ffmpeg` Releases, rögzített címkével és SHA-256-tal. Az editor mainen ez már így van (`packaging/ffmpeg-version.env`: `CFA4_FFMPEG_PREBUILT_REPO=ubuntuokos/CFA--ffmpeg`, `CFA4_FFMPEG_PREBUILT_TAG=ffmpeg-9.1-cfa4-1`, két hash). A cél: az AI_modules ugyanezt használja, ne a régi tároló kiadását.

## 2. Mi tér el ma (mérve a két fán, 12-11)
| Fájl | Állapot az AI_modulesban |
|---|---|
| `scripts/dev/fetch-ffmpeg.sh` | a letöltési cím fixen `https://github.com/ubuntuokos/CFA4-editor/releases/download/…` (4 sor eltér) |
| `packaging/ffmpeg-version.env` | nincs `CFA4_FFMPEG_PREBUILT_REPO`; a címke és a két hash azonos az editoréval; a cache-revízió régebbi (v8, az editoron v10) |
| `.github/workflows/cfa4-ffmpeg-prebuilt.yml` | régi változat (a kiadást a saját tárolóba tölti, nem a CFA--ffmpeg-be); az `if: github.repository == 'ubuntuokos/CFA4-editor'` őr miatt az AI_modulesban amúgy sem fut |
| `packaging/ffmpeg-version-allowlist.txt` | hiányzik az 1 sor a `docs/ffmpeg.md`-hez |
| `docs/ffmpeg.md` | nincs (az editoron ez az egyetlen leírás) |
| `build-ffmpeg.sh`, `check_ffmpeg_version.py`, `stage-ffmpeg.sh` | azonos az editoréval |

## 3. Teendők: két PR
**PR 1, `ubuntuokos/CFA4-AI_modules` (AI_modules gazda):**
1. `packaging/ffmpeg-version.env`: az editor `CFA4_FFMPEG_PREBUILT_REPO` sora, a magyarázó megjegyzéssel és a cache-revízióval együtt. A címke és a hash **nem változik** (már azonos), a `.env` marad az egyetlen hely.
2. `scripts/dev/fetch-ffmpeg.sh`: a letöltési cím `${CFA4_FFMPEG_PREBUILT_REPO}` a `.env`-ből (az editor változata, bájtra).
3. `docs/ffmpeg.md`: az editor változatának másolata (változatlan tartalommal; a SYNC-1 szerinti teljes másolat), és a hozzá tartozó sor az allowlistben.
4. `.github/workflows/cfa4-ffmpeg-prebuilt.yml`: az editor változatának másolata (az őr miatt az AI_modulesban nem fut; a másolat csak a szétcsúszást akadályozza).
5. Nem változik: kiadott archívumot nem cserélünk le, `latest`-re nem hivatkozunk, hash-t csak a `.env`-ben rögzítünk.

**PR 2, `ubuntuokos/CFA--ffmpeg`:** a kiadási workflow és a README „Használat más projektekből” szakasza az AI_modules-t is nevezze meg felhasználóként (a tárolóban lévő pontos tartalmat a PR előtt át kell nézni).
**Korlát, amit jelzek:** ez a tároló nincs a munkamenet tárolói között (editor, AI_modules, sdk, private), ezért ide a PR-t csak akkor lehet megnyitni, ha István a tárolót hozzáadja a projekthez; addig a PR 2 tartott, és a PR 1 ettől független (a letöltés a már kiadott címkére mutat).

## 4. Elfogadási feltételek
- `python3 scripts/ci/check_ffmpeg_version.py` zöld (a verzió csak a `.env`-ben szerepel).
- `bash -n scripts/dev/fetch-ffmpeg.sh`; `scripts/dev/fetch-ffmpeg.sh` Ubuntu 24.04-en kilép 0-val, és az `/opt/cfa4/ffmpeg-9.1/bin/ffmpeg -version` 9.1-et mond (a hash egyezik).
- `packaging/linux/test_stage_ffmpeg.py` és a `cargo xtask assets`, `fmt-check`, `layers` zöld; az AI_modules saját CI-je zöld.
- A diff csak a fenti fájlokat érinti; az editorral való egybevágás: `diff` a másolt fájlokra üres.

## 5. Kockázat és nem része
- Nem köt új hash-t, nem épít FFmpeg-et, nem módosít Rust- vagy Python-kódot.
- Kockázat alacsony; ha a letöltés valamiért elbukik, a `build-ffmpeg.sh` tartalék változatlan.
- Fordítási katalógust nem érint.

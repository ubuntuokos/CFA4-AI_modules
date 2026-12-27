# CFA4-AI-F6-0 – audit jelentés (jóváhagyásra; md, nem PR)

**Dátum:** 2026-12-19. **Alap:** CFA4-AI-F6-TERV-2026-12-13 (jóváhagyva 2026-12-19). **Állapot:** JÓVÁHAGYVA István által (2026-12-19) részleges tartalommal; a repólicenc-ellenőrzés külön, nyitott tétel (böngésző nem elérhető). A közös PyTorch-verem része kész (élő forrásból), a jelöltrepók licenc-ellenőrzése **blokkolt** (lásd 3.).

## 1. Hatókör (a repó `docs/ai/200-tipus-besorolas.csv`-ből, számolva)
A „Kapu = AI-F6” sorok: **120** típus (a terv 126-ot említett a futtató szerint; a 6 különbség a „PyTorch + ONNX (mélység)” és az ONNX+M1 sorok kapuja, ezek F4/F5 tagok, nem F6 — a terv 126-os száma tehát felülvizsgálandó a jóváhagyás szerinti családonkénti ütemezésnél).
| Motorcsalád | Típus (F6) | Fő jelöltazonosítók (a CSV szerint; licenc ellenőrizendő) |
|---|---:|---|
| M1 videódiffúzió | 64 | COMFY, VIDCOMP, MOLD, WAN22, DRAGNUWA, RAVE |
| M2 hangvezérelt arc/avatár | 12 | ANIPOR, HALLO(2), LIVE, SADT, JOY, ECHO2 |
| M8 LLM-vezérelt pipeline | 28 | → LLM-sor (OpenSet-LLM-002), nem F6-munka |
| M9 3D/térbeli | 13 | GS, FOURD, NERF, NVS, MDV, STEREO |
| M6 (ONNX+PyTorch rész) | 3 | VIDEOINP, DIFFUER, SVOR, VANISH |

## 2. Közös PyTorch-verem (élő forrás: PyPI és download.pytorch.org, 2026-12-19)
- `torch` 2.14.1 (PyPI: Python ≥3.11); Linux x86_64 wheel-ek: **cu126, cu130** a 2.14.1-hez (cp314/cp315), **cu128 indexen csak 2.11.0** látszik a legfrissebb. → A „CUDA 12.x” alap (D4) a **cu126**-ra szűkül a 2.14.x ágon; cu128 csak régebbi torch-csal. **Javaslat:** egyetlen környezet torch 2.14.x + cu126; cu130 csak indokolt kivételként (István 2026-11-27: a 13.x is elfogadott).
- `diffusers` 0.43.0 (Apache-2.0, Python ≥3.11), `transformers` 5.27.1 (Apache-2.0), `accelerate` 1.16.0 (Apache), `safetensors` 0.8.0, `xformers` 0.0.36, `flash-attn` 2.8.3.post2 (PyPI-n nincs megadott licenc → külön ellenőrizendő; csak forrásból épülő, hordozhatóság-kockázat).
- Következmény: Python ≥3.11 minden fő csomagnál; a repó Python-verziója (uv lock) ennek megfelel. A modellek egyedi, régi követelményei (pl. régi torch/diffusers pin) **ütközési lista** tárgya: ezt csak a jelölt-repók requirements-ének élő olvasása adja (3.).

## 3. Jelölt-repók: kód-licenc és függőségi pin (élő forrás: raw.githubusercontent.com, 2026-12-19, main/master)
Forrás: a LICENSE-fájl és a requirements.txt / pyproject.toml nyers szövege; két független olvasat (koordinátori keresés és saját szkript) egyezik. **Nem ellenőrzött:** utolsó commit, archivált állapot, átnevezés (a GitHub API a külső repókra nem elérhető), és **a modellsúlyok licence** (külön, a felhasználó letöltéskori kártyája szerint; nem tiltó ok).
| Repó | Kód-licenc | torch / diffusers / transformers (repó szerint) |
|---|---|---|
| Wan2.1 | Apache-2.0 | >=2.4.0 / >=0.31.0 / >=4.49.0 |
| Wan2.2 | Apache-2.0 | >=2.4.0 / >=0.31.0 / >=4.49.0,<=4.51.3 |
| FramePack | Apache-2.0 | – / ==0.33.1 / ==4.46.2 |
| LatentSync | Apache-2.0 | ==2.5.1 / ==0.32.2 / ==4.48.0 |
| Sonic | **CC BY-NC-SA 4.0** (NC; a kód-licenc GPL-kompatibilitása külön vizsgálandó, NC önmagában nem kizáró) | ==2.2.1 / ==0.29.0 / ==4.43.2 |
| MimicMotion | **nincs LICENSE-fájl** (main/master) → nem ellenőrzött, nem használható addig | – |
| DiffuEraser | Apache-2.0 | ==2.3.1 / ==0.29.2 / ==4.41.1 |
| nerfstudio | Apache-2.0 | >=1.13.1 / ==0.16.1 (extra) / ==4.29.2 (extra) |
| CogVideo | Apache-2.0 | >=2.8.0 / >=0.35.2 / >=4.57.1 |
| LTX-Video | Apache-2.0 | >=2.1.0 / >=0.28.2 / >=4.47.2,<4.52 |
| Pyramid-Flow | MIT | ==2.1.2 / >=0.30.1 / ==4.39.3 |
| MotionCtrl | Apache-2.0 | ==1.13.1 / – / – |
| echomimic_v2 | Apache-2.0 | – / ==0.31.0 / >=4.46.3 |
| hallo2 | MIT | – / ==0.32.2 / ==4.39.2 |
| InfiniteTalk | Apache-2.0 | – / >=0.31.0 / >=4.49.0 |
| LivePortrait | MIT | – / – / ==4.38.0 |
| MusePose | MIT | ==2.0.1 / >=0.24.0,<=0.27.2 / ==4.33.1 |
| 4DGaussians | Apache-2.0 | ==1.13.1 / – / – |
| metric_depth_video_toolbox | MIT | nincs függőségfájl |
| StereoCrafter | **nincs LICENSE-fájl** → nem ellenőrzött | ==2.0.1 / ==0.29.2 / ==4.42.3 |
| NVIDIA/Cosmos | OpenMDW-1.1 (nem szabványos; külön jogi olvasat kell) | nincs függőségfájl |
| cosmos-predict2 | Apache-2.0 | ==2.6.0 / ==0.33.1 / ==4.51.3 |
| cosmos-transfer2 | **nincs LICENSE-fájl** → nem ellenőrzött | – |
| svor | Apache-2.0 | – / >=0.30.1,<=0.31.0 / ==4.46.2 |
| VideoVanish | **nincs LICENSE-fájl** → nem ellenőrzött | – |

## 3a. Következtetések az egyetlen közös környezetre
1. **A zárolt verem (torch 2.14.1, diffusers 0.43.0, transformers 5.27.1) ütközik a repók kemény pinjeivel**: a legtöbb repó transformers 4.x-et ír elő (==4.33…4.51.3, vagy <4.52/<=4.51.3), amit a 5.27.1 nem teljesít; a torch ==1.13–2.6 pinek is. Egy közös környezetben a repók **saját kódja** nem futtatható változtatás nélkül.
2. **Javaslat:** a CFA4 nem a repók saját szkriptjeit futtatja, hanem a **diffusers/transformers natív csővezetékeit** a felhasználó által letöltött súlyokkal (a Wan, LTX, CogVideo, FramePack, Cosmos-predict2 családnak van diffusers-támogatása; ezt a F6-3-ban a kiválasztott családra kell igazolni az élő diffusers-dokumentációból). Ahol csak a repó saját kódja létezik és kemény régi pinje van (Sonic, MusePose, hallo2, LivePortrait, DiffuEraser, 4DGaussians, MotionCtrl), ott a terv szerinti kivétel jár: **külön környezet írásos indoklással** (R: ADR-0008 3. pont), vagy a család elmarad az F6-ból.
3. **Az első család (D3) jelöltjei** tiszta Apache-2.0 kóddal és ütközésmentes pinnel: Wan2.1/2.2 (de a Wan2.2 `transformers<=4.51.3`!), CogVideo (>=; Wan2.1 és InfiniteTalk is >=), LTX-Video (`<4.52` ütközik a 5.x-szel). **Legkevésbé ütköző:** Wan2.1 (csak >=), CogVideo, InfiniteTalk. A transformers 5.x kompatibilitása a diffusers-csővezetékekkel az F6-3 elején igazolandó.
4. **Nem használható addig:** MimicMotion, StereoCrafter, cosmos-transfer2, VideoVanish (nincs LICENSE-fájl, R3.2: licenc nélküli kód nem vehető át; futtatásuk külön worker-folyamatban is csak tisztázott licenccel). Sonic: NC, GPL-kompatibilitás külön döntés.
5. A repók utolsó commitja és archivált állapota API-hozzáférés nélkül nem ellenőrizhető; ha kell, külön kérés.

## 4. VRAM-szintek (előzetes, mérés nélkül — a mérés F6-3 feladata, RTX 3060 12 GB-on)
12 GB: feltételes (480–720p, kisebb modell; a 200-terv szerint); 16/24/48 GB: a manifest szintjei szerint. Konkrét modellenkénti szám csak a 3. szerinti olvasás és mérés után adható; kitalált szám nem kerül be.

## 5. Következő lépés
A jelentés 3./3a. része István jóváhagyására vár. Döntés kell: a 3a/2. pont (natív diffusers-csővezetékek + külön környezet csak indoklással). Az F6-1 PR (#278) érvényes marad; a `transformers` pin a F6-3 kompatibilitási igazolása után módosulhat.

## 6. Változásnapló
- 2026-12-19: részleges jelentés (verem élő forrásból; repólicencek blokkolva).
- 2026-12-19: István jóváhagyta a részleges jelentést; F6-1 indul (csak a verem, modellspecifikus pin nélkül).
- 2026-12-19 (később): a repólicenc/pin tábla élő nyers fájlokból (3., 3a.).
- 2026-12-19: István döntése: natív diffusers-csővezetékek futnak a repók saját kódja helyett; régi pin-es családok külön környezetet csak írásos indoklással kapnak, vagy kimaradnak.
- 2026-12-19: István a teljes jelentést jóváhagyta; véglegesítve. Bevitel: CFA4-Plans (a gazda olvasztja).

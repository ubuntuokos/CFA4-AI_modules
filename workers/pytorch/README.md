# workers/pytorch – közös PyTorch-környezet (AI-F6-1)

Az ADR-0008 3. lezárt pontja és a jóváhagyott CFA4-AI-F6-TERV (2026-12-19) szerint **egyetlen** uv-vel rögzített környezet
szolgálja az F6 összes PyTorch-képességét. Modellenkénti venv nincs; külön környezet csak írásos indoklással kaphat egy modell.

- `pyproject.toml`: pontos (`==`) verziók, a `torch` csak a `pytorch-cu126` indexről (CUDA 12.6), csak Linux x86_64.
- `uv.lock`: minden csomag hash-sel (`uv sync --frozen --require-hashes`-szerű, determinisztikus telepítés).
- Verziók forrása: PyPI és download.pytorch.org, 2026-12-19 (F6-0 audit jelentés 2. pont). A cu130 csak indokolt kivétel.
- `torchaudio` (a stem-munka mintavétel-átalakítása); `torchcodec` nincs, a dekódolást a CFA4 végzi.
- Nincs benne `xformers` és `flash-attn` (licenc/hordozhatóság: F6-0 szerint külön döntés), és nincs modellspecifikus pin.
- **Nincs modellfájl.** A CFA4 modellt nem terjeszt; a felhasználó tölti le, a licenc megmutatása és egyszeri elfogadása után.
- A telepítés csak a felhasználó egyszeri jóváhagyásával történik, futtatás közben nincs hálózat. A telepítő (egyszeri jóváhagyás) a Qt6-felület és a modellkezelő dolga, nem a workeré.
- A zárolt NVIDIA CUDA futtatókönyvtárak (`nvidia-*` wheel-ek) az NVIDIA saját licencével jönnek, a repóban csak a zárfájl hivatkozik rájuk; a
  gazdának jelzem a licencsorban (R3.3).

Telepítés (a `.venv` a worker saját, nem az editoré): `cd workers/pytorch && uv sync --frozen`.

## Worker-váz (AI-F6-2)

`cfa4_pytorch_worker/` a `cfa4-ai-workers` JSON-lines protokoll **1. verziójának** worker-oldala; indítás: `python -m cfa4_pytorch_worker`
(`PYTHONPATH=workers/pytorch`, a felügyelő üres környezettel indítja). A szerkesztőfolyamaton kívül fut (R5.4/R5.4a).

- `run` bemenet (ismeretlen mező elutasítva): `modelPath`, `modelSha256`, `licenseAccepted`, `arch`, `device` (`cpu` | `cuda:N`, kötelező),
  `vramBudgetBytes` (nem kötelező), `shape`, `data`. Kimenet: `shape`, `data`, `device`.
- A modellfájlt egyszer olvassa be, ellenőrzi az SHA-256-ot, és **ugyanazokat a bájtokat** tölti be; csak `safetensors` (pickle soha:
  hibás/ismeretlen formátum = hiba). `licenseAccepted` csak `true` lehet (a Job Manager az `ai.license_acceptance`-ből állítja).
- Az eszköz kifejezett és **csendesen soha nem vált**: hiányzó CUDA-eszköz = `invalid_request`, nincs CPU-tartalék.
- Per-GPU VRAM-főkönyv (`ledger.py`): a súlyok és a futás munkamemóriája előre foglalódik; ami nem fér a fizikailag szabad vagy a megadott
  keretbe, az `out_of_memory` (újrapróbálás nélkül). Valódi CUDA OOM: a modell kitöltődik, a főkönyv felszabadul, `out_of_memory`.
- Egy modell marad rezidens; más hash/eszköz esetén az előzőt előbb kiveszi (load → run → unload; a protokollban nincs külön load/unload üzenet,
  a `shutdown` és a folyamat vége is kiveszi).
- Minden bemeneti szám ellenséges: rang ≤ 8, elemszám ≤ 16 Mi (ellenőrzött szorzat), modell ≤ 1 GiB, nem véges szám elutasítva, sor ≤ 1 MiB.
- Összeomlás = `error` sor (`worker_crash`, rövid üzenet), a folyamat nem hal meg egy futás hibájától. A stdout a protokollcsatorna: minden más
  kimenet a stderr-re megy. Hálózat nincs (`HF_HUB_OFFLINE=1`), modelletöltés nincs.
- `cancel`: a rövid (`modelPath`-os) futás nem szakítható meg, a felügyelő a türelmi idő után kilövi (mint az ONNX-workernél); a stem-munka két darab
  között figyeli, és `cancelled` sorral válaszol.

Tesztmodell: egy `linear_relu` (`weight` [out,in], `bias` [out]) safetensors; a tesztek a bájtokat maguk állítják elő, a repóba modellfájl nem kerül.
Teszt: `python -m pytest python/tests/test_pytorch_worker.py` (a valódi-torch teszt csak torch+safetensors mellett fut) és
`CFA4_PYTORCH_PYTHON=<interpreter torch-csal> cargo test -p cfa4-ai-workers --test pytorch_worker` (valódi felügyelőn át; nélküle kihagyja).
GPU-s mérés `run-minspec.sh` alatt: a `deferred-physical-tests.md` sora.
## Stem-szétválasztás (audio mesterterv 18. fejezet, S2)

`operation` mezőt tartalmazó `run` bemenet = stem-munka (a szerződés: `crates/audio-pipeline/src/stems.rs`; ellenőrzés: `stem_request.py`).
A `params.jobDir` létező abszolút mappa: benne van a dekódolt forrás (32 bites float, csatornánként váltakozva), és oda kerülnek a
`<stem>.f32` fájlok, csak teljes eredményként, meglévő fájlt soha nem írva felül.

- A hálózat a donor Stem Fission változatlan kódja (`stem_fission/`, MIT); a dalhosszú ciklus (`stem_engine.py`) blokkonként dolgozik lemezen,
  ezért a memóriaigény nem nő a hosszal, és darabonként jelent haladást és figyeli a megszakítást.
- A modellek és a forrás SHA-256 ellenőrzéssel, csak `safetensors`-ból töltődnek; a stem-munka a saját modelljeit a végén elengedi.
- Súly nincs a repóban és nem töltődik le; a valódi súlyokkal végzett futás és mérés a terv S4 lépése.
- Teszt: `python -m pytest python/tests/test_stem_worker.py` (a motortesztek apró, helyben generált súlyokkal futnak, torch + torchaudio +
  safetensors mellett; CPU-s wheel elég).

Nincs még: manifest v3 kötés (SDK, külön PR), a generatív család (F6-3), VRAM-szintek (F6-4).

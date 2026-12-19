# workers/pytorch – közös PyTorch-környezet (AI-F6-1)

Az ADR-0008 3. lezárt pontja és a jóváhagyott CFA4-AI-F6-TERV (2026-12-19) szerint **egyetlen** uv-vel rögzített környezet
szolgálja az F6 összes PyTorch-képességét. Modellenkénti venv nincs; külön környezet csak írásos indoklással kaphat egy modell.

- `pyproject.toml`: pontos (`==`) verziók, a `torch` csak a `pytorch-cu126` indexről (CUDA 12.6), csak Linux x86_64.
- `uv.lock`: minden csomag hash-sel (`uv sync --frozen --require-hashes`-szerű, determinisztikus telepítés).
- Verziók forrása: PyPI és download.pytorch.org, 2026-12-19 (F6-0 audit jelentés 2. pont). A cu130 csak indokolt kivétel.
- Nincs benne `xformers` és `flash-attn` (licenc/hordozhatóság: F6-0 szerint külön döntés), és nincs modellspecifikus pin.
- **Nincs modellfájl.** A CFA4 modellt nem terjeszt; a felhasználó tölti le, a licenc megmutatása és egyszeri elfogadása után.
- A telepítés csak a felhasználó egyszeri jóváhagyásával történik, futtatás közben nincs hálózat. A telepítő és a worker-váz az F6-2
  (az F2 `cfa4-ai-workers` után).
- A zárolt NVIDIA CUDA futtatókönyvtárak (`nvidia-*` wheel-ek) az NVIDIA saját licencével jönnek, a repóban csak a zárfájl hivatkozik rájuk; a
  gazdának jelzem a licencsorban (R3.3).

Telepítés (a `.venv` a worker saját, nem az editoré): `cd workers/pytorch && uv sync --frozen`.

# Where developers keep downloaded AI models

Owner's decision (2027-01-02): every development session and every test downloads AI models into **one folder**,
`/opt/AI-modells/CFA4` (spelled exactly so), never scattered across repositories, `target/` or temporary folders.

- **Default:** `/opt/AI-modells/CFA4` (`cfa4_speech::models::DEV_MODELS_DIR`, `scripts/dev/models-dir.sh`).
- **Override:** `$CFA4_MODELS_DIR` wins when set. The cloud CI and any machine without `/opt/AI-modells` use it
  (or the fallback below); the folder is never created by a test.
- **Layout:** `<root>/<model-id>/<files>` (for example `<root>/whisper-tiny/`, `<root>/silero-vad/`). Tests search
  `$CFA4_MODELS_DIR`, then `/opt/AI-modells/CFA4`, then `<repo>/target/models` (last resort, only for an existing copy).
- **Scripts with a `--model`/`--weights`/`--onnx-dir` argument** (`scripts/dev/f3-align`, `scripts/dev/vsr-measure`,
  `scripts/llm-engine/measure.py`) take a path: download into `$(scripts/dev/models-dir.sh)/<id>/` and pass that.
- Tests never download (R6.4); a missing model prints SKIPPED.
- This is the *developer* folder. The product's model store stays the user's own choice (no silent default, AC-25).

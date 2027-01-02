# Fixed AI-model folder for developer and test sessions

Owner decision (István, 2027-01-02; AGENTS rule R4.8): developer and test sessions on the owner's machine
download, convert and copy AI models (weights, checkpoints, tokenizers and their side files) **only** into
`/opt/AI-modells/CFA4` (spelled exactly so) and its subfolders. No model goes to `~/.cache`, `~/.local/share`,
`/tmp` or the work tree.

- **Before any model step:** `source scripts/dev/ai-models-env.sh`. It points `HF_HOME`, `HF_HUB_CACHE`,
  `TORCH_HOME`, `XDG_CACHE_HOME`, `OLLAMA_MODELS`, `CFA4_MODELS_DIR`, `CFA4_PIPER_MODELS_DIR` and
  `CFA4_TEST_LLM_MODEL_DIR` into the folder. If the folder is missing or not writable the script fails and the
  step must not run (no fallback place).
- **Tests:** the model-dependent tests look in `$CFA4_MODELS_DIR`, then `/opt/AI-modells/CFA4` (layout
  `<id>/`, e.g. `silero-vad/`, `whisper-*/`), then `target/models` (old place, kept only for reading).
  The Piper worker test uses `/opt/AI-modells/CFA4` and the LLM worker test `/opt/AI-modells/CFA4/llm`
  when their variables are unset. Without a model the tests still print SKIPPED; they never download.
- **Other machines / CI:** `CFA4_AI_MODELS_ROOT=/other/path` replaces the folder for the script only.
- **Not changed:** the product's model store is still chosen by the user (no silent default, AC-25), and an
  existing model elsewhere on the machine is neither deleted nor moved by this rule. A new download still needs
  the permission the plan or R4.7 gives.

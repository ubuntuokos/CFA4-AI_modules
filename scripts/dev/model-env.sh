# shellcheck shell=bash
# Source this before downloading any AI model on the owner's machine (reference-machine.md):
#   source scripts/dev/model-env.sh
# Every model and model cache goes under one folder, not into ~/.cache or ~/.local/share.
export CFA4_MODELS_DIR="${CFA4_MODELS_DIR:-/opt/AI-modells/CFA4}"
export HF_HOME="$CFA4_MODELS_DIR/huggingface"
export HF_HUB_CACHE="$HF_HOME/hub"
export TORCH_HOME="$CFA4_MODELS_DIR/torch"
export OLLAMA_MODELS="$CFA4_MODELS_DIR/ollama"

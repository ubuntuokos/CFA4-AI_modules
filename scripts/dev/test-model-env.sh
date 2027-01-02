# shellcheck shell=sh
# Development and test runs on the owner's machine keep every AI model in one folder
# (AGENTS.md R4.8, CFA4-MODEL-MANAGER-001 chapter 17).
#
#   . scripts/dev/test-model-env.sh || exit 1
#
# The folder must exist and be writable; nothing is redirected elsewhere.

_cfa4_models=/opt/AI-modells/CFA4

if [ ! -d "$_cfa4_models" ] || [ ! -w "$_cfa4_models" ]; then
    echo "test-model-env: $_cfa4_models is missing or not writable; no model may go elsewhere" >&2
    unset _cfa4_models
    # shellcheck disable=SC2317
    return 1 2>/dev/null || exit 1
fi

export CFA4_MODELS_ROOT="$_cfa4_models"
export CFA4_MODELS_DIR="$_cfa4_models/speech"
export HF_HOME="$_cfa4_models/huggingface"
export HF_HUB_CACHE="$_cfa4_models/huggingface/hub"
export TORCH_HOME="$_cfa4_models/torch"
export XDG_CACHE_HOME="$_cfa4_models/.cache"
export OLLAMA_MODELS="$_cfa4_models/ollama"
export LIGHTCRAFT_FACE_MODELS="$_cfa4_models/lightcraft-faces"
unset _cfa4_models

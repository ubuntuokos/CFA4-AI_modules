#!/usr/bin/env bash
# Starts the Qt6 app for testing on the owner's machine: every AI model is kept in one folder
# (docs/development/reference-machine.md). Arguments go to cfa4-qt.
set -euo pipefail

export CFA4_MODELS_DIR="${CFA4_MODELS_DIR:-/opt/AI-modells/CFA4}"
export HF_HOME="$CFA4_MODELS_DIR/.hf"
export TORCH_HOME="$CFA4_MODELS_DIR/.torch"

if [[ ! -d "$CFA4_MODELS_DIR" || ! -w "$CFA4_MODELS_DIR" ]]; then
    echo "The model folder does not exist or is not writable: $CFA4_MODELS_DIR" >&2
    exit 1
fi

cd "$(dirname "$0")/../.."
exec .venv/bin/cfa4-qt "$@"

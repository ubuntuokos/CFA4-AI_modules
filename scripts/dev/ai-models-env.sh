#!/usr/bin/env bash
# Fixed AI-model folder for developer and test sessions on the owner's machine
# (owner decision, István, 2027-01-02; R4.8). Source it BEFORE any download, conversion or copy of a model:
#   source scripts/dev/ai-models-env.sh
# All default model places are pointed at /opt/AI-modells/CFA4 (spelled exactly so). The folder must exist and be
# writable, otherwise this stops with an error (no fallback to ~/.cache, /tmp or the work tree).
# Override for CI or another machine: CFA4_AI_MODELS_ROOT=/other/path (tests only; the product's own store
# choice by the user is not changed).
#
# This file is meant to be sourced; the checks below return instead of exiting the caller's shell.

_cfa4_root="${CFA4_AI_MODELS_ROOT:-/opt/AI-modells/CFA4}"
if [[ ! -d "$_cfa4_root" || ! -w "$_cfa4_root" ]]; then
  echo "ai-models-env: $_cfa4_root is missing or not writable; no model step may run (R4.8)." >&2
  unset _cfa4_root
  return 1 2>/dev/null || exit 1
fi

export CFA4_AI_MODELS_ROOT="$_cfa4_root"
export CFA4_MODELS_DIR="$_cfa4_root"
export CFA4_PIPER_MODELS_DIR="$_cfa4_root"
export CFA4_TEST_LLM_MODEL_DIR="$_cfa4_root/llm"
export HF_HOME="$_cfa4_root/huggingface"
export HF_HUB_CACHE="$_cfa4_root/huggingface/hub"
export TORCH_HOME="$_cfa4_root/torch"
export OLLAMA_MODELS="$_cfa4_root/ollama"
# XDG_CACHE_HOME is redirected too, so libraries that cache models there stay inside the folder.
export XDG_CACHE_HOME="$_cfa4_root/xdg-cache"
mkdir -p "$HF_HUB_CACHE" "$TORCH_HOME" "$OLLAMA_MODELS" "$XDG_CACHE_HOME" "$CFA4_TEST_LLM_MODEL_DIR" 2>/dev/null || {
  echo "ai-models-env: cannot create the subfolders under $_cfa4_root (R4.8)." >&2
  unset _cfa4_root
  return 1 2>/dev/null || exit 1
}
unset _cfa4_root

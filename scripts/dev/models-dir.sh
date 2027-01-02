#!/usr/bin/env bash
# Prints the folder where this machine keeps downloaded AI models (tests, dev scripts, manual downloads).
# Owner's rule (2027-01-02): one shared folder, /opt/AI-modells/CFA4, not per-repository or temporary copies.
# $CFA4_MODELS_DIR overrides it (cloud CI, machines without /opt/AI-modells). Creates nothing, downloads nothing.
# Use:  MODELS="$(scripts/dev/models-dir.sh)"; python measure.py --model "$MODELS/<id>/..."
set -euo pipefail
printf '%s\n' "${CFA4_MODELS_DIR:-/opt/AI-modells/CFA4}"

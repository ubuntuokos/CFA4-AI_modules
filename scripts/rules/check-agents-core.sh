#!/usr/bin/env bash
# CFA4-DEV-RULES-SYNC-001: checks that ./AGENTS.md carries the shared CFA4 rule core
# (hash in docs/rules/agents-core.sha256) and that CLAUDE.md starts with @AGENTS.md.
# Thin wrapper over scripts/ci/agents_core.py; no network, no compilation.
set -euo pipefail
cd "$(dirname "$0")/../.."
exec python3 -I scripts/ci/agents_core.py check

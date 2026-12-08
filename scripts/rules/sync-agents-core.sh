#!/usr/bin/env bash
# CFA4-DEV-RULES-SYNC-001: copies this repository's AGENTS.md core into another CFA4
# repository checkout (relinking files it lacks to CFA4-editor main, keeping its
# repository-specific section), writes its hash file and the @AGENTS.md import.
# Usage: scripts/rules/sync-agents-core.sh <target repository root>
set -euo pipefail
if [ "$#" -ne 1 ]; then
  echo "usage: $0 <target repository root>" >&2
  exit 2
fi
target="$(cd "$1" && pwd)"
cd "$(dirname "$0")/../.."
exec python3 -I scripts/ci/agents_core.py sync "$target"

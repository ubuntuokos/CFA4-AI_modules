#!/bin/sh
# Starts the Qt 6 application for testing, with every model kept in /opt/AI-modells/CFA4
# (scripts/dev/test-model-env.sh). Arguments go to cfa4-qt.
set -eu
repo=$(cd "$(dirname "$0")/../.." && pwd)
# shellcheck source=scripts/dev/test-model-env.sh
. "$repo/scripts/dev/test-model-env.sh"
cd "$repo"
exec .venv/bin/cfa4-qt "$@"

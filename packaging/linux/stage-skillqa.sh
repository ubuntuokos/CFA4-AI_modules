#!/usr/bin/env bash
# Stages the skill-QA entry point (SKILLEVALUATOR-001, PK-1; plan 15.2) into a package root.
# Used by package.sh (deb, tar, AppImage) and the Flatpak manifest, so all four formats carry the same
# closed set: cfa4_devtools/__init__.py + cfa4_devtools/skillqa and its one first-party import cfa4_audit
# (imported lazily, with psycopg from the system), the report schema, the default policy and the scanner installer with its hash pins.
# Usage: stage-skillqa.sh <source root> <dest prefix>   (dest prefix: STAGE/usr, or /app)
set -euo pipefail
src="${1:?source root}"
dest="${2:?destination prefix}"
py="$dest/lib/cfa4/python"
mkdir -p "$py/cfa4_devtools"
cp "$src/python/cfa4_devtools/__init__.py" "$py/cfa4_devtools/"
cp -R "$src/python/cfa4_devtools/skillqa" "$py/cfa4_devtools/"
cp -R "$src/python/cfa4_audit" "$py/"
find "$py" -name __pycache__ -type d -prune -exec rm -rf {} +
sh="$dest/share/cfa4/skills"
install -Dm644 "$src/config/dev/skillqa-policy.toml" "$sh/policy/skillqa-policy.toml"
install -Dm644 "$src/docs/development/skillevaluator/schemas/cfa4.skillqa.report.v1.schema.json" \
  "$sh/schemas/cfa4.skillqa.report.v1.schema.json"
# The scanner installer and its pins (PK-2): the SkillSpector runtime itself is installed only on the user's request.
install -Dm755 "$src/packaging/linux/install-scanner.sh" "$dest/lib/cfa4/skills/install-scanner"
for f in skillspector-version.env skillspector-2.13.7.lock skillspector-2.13.7.build.lock; do
  install -Dm644 "$src/docs/development/skillevaluator/$f" "$sh/scanner/$f"
done
# Licence and notices of the scanner (PK-3): ships even though the runtime itself is installed on request.
for f in LICENSE THIRD_PARTY_NOTICES.md README.txt dependencies.tsv; do
  install -Dm644 "$src/docs/third-party/skillspector/$f" "$dest/share/doc/cfa4/skillspector/$f"
done
# -P: the staged package, never a checkout's python/ that the caller's directory would put first
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH="$py" python3 -P -c '
import cfa4_devtools.skillqa as q
from cfa4_devtools.skillqa import gate
assert gate.DEFAULT_POLICY.is_file() and gate.DEFAULT_POLICY.parts[-4:-1] == ("cfa4", "skills", "policy"), gate.DEFAULT_POLICY
assert gate.load_policy().version >= 1
' || { echo "error: the staged skill-QA entry point does not import or find its policy" >&2; exit 1; }

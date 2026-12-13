#!/usr/bin/env bash
# P3 trigger watch (plan CFA4-FEJLESZTESI-ELLENOR-001, section 3, items 13-15).
# Prints "FINDINGS" when a P3 trigger is met and its module job is not in the gate workflow yet.
# Read-only: lists tracked files and greps them. Never installs or changes anything.
set -u
cd "$(git rev-parse --show-toplevel)" || exit 0
gate=.github/workflows/cfa4-gate.yml
found=0
has_job() { grep -qE "^  $1:" "$gate" 2>/dev/null; }
report() { echo "P3 trigger met: $1. Implement the '$2' module (plan item $3)."; found=1; }

echo "### P3 trigger watch"

npm=$(git ls-files | grep -E '(^|/)(package\.json|package-lock\.json|npm-shrinkwrap\.json|yarn\.lock|\.yarnrc\.yml|pnpm-lock\.yaml)$|\.tsx?$' | grep -vE '(^|/)(vendor|node_modules)/' | head -3)
if [ -n "$npm" ] && ! has_job npm; then report "npm/Yarn/TypeScript file tracked ($(echo "$npm" | tr '\n' ' '))" npm 13; fi

qml=$(git ls-files | grep -E '\.qml$|(^|/)qmldir$|(^|/)\.qmllint\.ini$|\.qmlproject$' | grep -vE '(^|/)vendor/' | head -3)
if [ -n "$qml" ] && ! has_job qmllint; then report "QML file tracked ($(echo "$qml" | tr '\n' ' '))" qmllint 14; fi

qt=$( { git ls-files -z '*.c' '*.cc' '*.cpp' '*.cxx' '*.h' '*.hpp' | xargs -0 -r grep -lE '#include *<Q[A-Za-z]+|Q_OBJECT|Q_GADGET' 2>/dev/null
        git ls-files -z '*CMakeLists.txt' | xargs -0 -r grep -lE 'find_package\(Qt6|Qt6::' 2>/dev/null
        git ls-files | grep -E '(^|/)compile_commands\.json$'; } | grep -vE '(^|/)vendor/' | head -3)
if [ -n "$qt" ] && ! has_job clazy; then report "Qt C++ source or compile database tracked ($(echo "$qt" | tr '\n' ' '))" clazy 14; fi

if [ -n "$npm" ] && has_job npm; then echo "Socket (item 15): the npm module is live; the Socket decision is the owner's (external service). Nothing is installed here."; fi

if [ "$found" -eq 0 ]; then echo "No P3 trigger met (or its module is already in the gate)."; else echo FINDINGS; fi
exit 0

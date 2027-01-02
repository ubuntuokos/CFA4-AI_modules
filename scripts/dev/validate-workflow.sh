#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Validation of CFA4-DONOR-UPSTASH-WORKFLOW-001: the V rows of 13.1 and the times of R8.5.
# Builds first, then runs the tests and measurements with no network (V22).
# Needs PostgreSQL server binaries (CFA4_PG_BIN). Output: target/validate-workflow/.
# A row without a passing test here is NOT_RUN, never PASS.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=target/validate-workflow
mkdir -p "$out"
export CFA4_PG_REQUIRE=1
crates=(-p cfa4-workforce -p cfa4-workforce-store -p cfa4-tasks -p cfa4-ai-store -p cfa4-ai-service)
cargo test --release "${crates[@]}" --no-run

# A new network namespace with only the loopback device (`ip` brings it up). Root needs no user
# namespace, and must not use one: PostgreSQL could not be handed to its own user. Without a
# namespace V22 stays NOT_RUN.
ns=(unshare -n)
if [ "$(id -u)" -ne 0 ]; then ns=(unshare -rn); fi
offline=()
if "${ns[@]}" ip link set lo up 2>/dev/null; then
    offline=("${ns[@]}" sh -c 'ip link set lo up && exec "$@"' sh)
fi
tests=0
measure=0
"${offline[@]}" cargo test --offline --release "${crates[@]}" --no-fail-fast 2>&1 | tee "$out/tests.log" || tests=1
CFA4_PG_DURABLE=1 "${offline[@]}" cargo test --offline --release -p cfa4-workforce-store -p cfa4-ai-store measure_ -- --ignored --nocapture 2>&1 | tee "$out/measure.log" || measure=1

row() { # row ID REGEX: PASS only if at least one matching test passed and none failed
    if grep -Eq "^test ($2)[a-z0-9_]* \.\.\. FAILED" "$out/tests.log"; then echo "$1 FAIL"
    elif grep -Eq "^test ($2)[a-z0-9_]* \.\.\. ok" "$out/tests.log"; then echo "$1 PASS"
    else echo "$1 NOT_RUN"; fi
}
{
    echo "commit $(git rev-parse --short HEAD)"
    row V1 'v1_'
    row V2 'v2_'
    row V3 'v3_'
    row V4 'v3_v4_'
    row V5 'v2_v5_'
    for n in 6 8 9 10 11 12 13 14 15 16 17 18 19 20; do row "V$n" "([a-z0-9_]*::)?v${n}_"; done
    echo "V16 also needs the refusal of CLI, MCP and automation: CFA4-editor human_only test"
    row V7 'v7_'
    row V21 'v7_v21_'
    if [ "${#offline[@]}" -eq 0 ]; then echo "V22 NOT_RUN (no network namespace)"
    elif [ "$tests" -ne 0 ]; then echo "V22 FAIL"
    elif grep -Eiq '^name = "[^"]*(upstash|qstash|redis)' Cargo.lock; then echo "V22 FAIL (dependency)"
    else echo "V22 PASS"; fi
    echo "V23 NOT_RUN (CFA4-editor: python/tests/test_qt_workflows.py and a look at the window)"
    if [ "$measure" -eq 0 ] && grep -q '^MEASURE' "$out/measure.log"; then grep -h '^MEASURE' "$out/measure.log"
    else echo "R8.5 NOT_RUN (measurement failed, see measure.log)"; fi
} | tee "$out/summary.txt"
exit "$((tests | measure))"

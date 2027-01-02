#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# The F6 quality gates of CFA4-AMPERITE-INTEGRATION-001 for one model and one local build, on the
# machine that has the card. Writes report.txt and the logs into a new directory. It downloads
# nothing and records nothing in the database: the report is the evidence.
#
#   CFA4_AMPERITE_GPU=GPU-... scripts/amperite/f6-gates.sh <amperite-build-dir> <basalt> <model.basalt>
set -euo pipefail

[[ $# -eq 3 && -n ${CFA4_AMPERITE_GPU:-} ]] || { sed -n '3,8p' "$0" >&2; exit 2; }
build=$(realpath -e "$1") bin=$(realpath -e "$2") model=$(realpath -e "$3")
cd "$(dirname "$0")/../.."
pin=$(sed -n 's/^CFA4_AMPERITE_GIT_COMMIT=//p' packaging/amperite-version.env)
out=$(mktemp -d "${CFA4_AMPERITE_REPORT_DIR:-$HOME}/amperite-f6-XXXXXX")
report=$out/report.txt
failed=0

say() { printf '%s\n' "$*" | tee -a "$report"; }
run() { # gate-name log-file command...
    local name=$1 log=$out/$2
    shift 2
    if "$@" >"$log" 2>&1; then say "GATE $name PASS ($log)"; else say "GATE $name FAIL ($log)"; failed=1; fi
}

say "pinned commit: $pin"
say "binary sha256: $(sha256sum "$bin" | cut -d' ' -f1)"
say "gpu: $(nvidia-smi --query-gpu=name,uuid,driver_version --format=csv,noheader -i "$CFA4_AMPERITE_GPU")"
say "repository: $(git rev-parse HEAD)"
say "model: $(basename "$model")"
say "model sha256: $(sha256sum "$model" | cut -d' ' -f1)"

run doctor doctor.log env CUDA_VISIBLE_DEVICES="$CFA4_AMPERITE_GPU" "$bin" doctor
run kernel_parity parity.log env CUDA_VISIBLE_DEVICES="$CFA4_AMPERITE_GPU" ctest --test-dir "$build" -R parity --no-tests=error --output-on-failure

export CFA4_AMPERITE_MODEL=$model CFA4_AMPERITE_VERSION
CFA4_AMPERITE_VERSION=$("$bin" --version | head -n1)
say "version: $CFA4_AMPERITE_VERSION"
adapter() { cargo test --release -p cfa4-amperite-adapter --test real_model real_model_gates -- --exact --nocapture; }

CFA4_AMPERITE_BIN=$bin run adapter adapter.log adapter
grep '^GATE ' "$out/adapter.log" | tee -a "$report" || { say "GATE adapter NOT_RUN no gate lines"; failed=1; }

# The same run with the service under compute-sanitizer memcheck over the whole model.
sanitizer=$(command -v compute-sanitizer || echo /usr/local/cuda/bin/compute-sanitizer)
if [[ -x $sanitizer ]]; then
    wrapper=$out/basalt-memcheck
    printf '#!/bin/sh\n[ "$1" = serve ] && exec %q --tool memcheck --log-file %q %q "$@"\nexec %q "$@"\n' \
        "$sanitizer" "$out/memcheck.log" "$bin" "$bin" >"$wrapper"
    chmod +x "$wrapper"
    CFA4_AMPERITE_BIN=$wrapper run memcheck_workload memcheck-workload.log adapter
    if grep -q 'ERROR SUMMARY: 0 errors' "$out/memcheck.log" 2>/dev/null; then
        say "GATE memcheck PASS ($out/memcheck.log)"
    else
        say "GATE memcheck FAIL no clean summary ($out/memcheck.log)"
        failed=1
    fi
else
    say "GATE memcheck NOT_RUN compute-sanitizer not found"
    failed=1
fi

say "GATE ppl_kld NOT_RUN no reference run is defined yet"
say "GATE expert_cache NOT_RUN no comparison is defined yet"
say "The model stays UNVALIDATED while any applied gate is FAIL or NOT_RUN. Report: $report"
exit "$failed"

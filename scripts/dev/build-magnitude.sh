#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the pinned Magnitude inference service OUTSIDE the CFA4 repository (plan D2, F2).
#   scripts/dev/build-magnitude.sh [--out DIR] [--verify-repro]
# - fetches only the pinned commit, checks commit, tree and `git archive` SHA-256 against
#   packaging/magnitude-version.env (a mismatch stops the build);
# - builds with `cargo build --locked --release` under the upstream's own toolchain;
# - --verify-repro builds twice in two different directories (paths remapped) and compares
#   the binary SHA-256. The result is printed, never assumed.
# Never downloads a model. Network is used only to fetch the pinned source and crates.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
# shellcheck disable=SC1091
set -a; . "$here/packaging/magnitude-version.env"; set +a

out="${CFA4_MAGNITUDE_OUT:-$here/target/magnitude}"
verify=0
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    --verify-repro) verify=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
mkdir -p "$out"

fetch_source() { # $1 = destination
  local dest="$1"
  rm -rf "$dest"; mkdir -p "$dest"
  git -C "$dest" init -q
  git -C "$dest" fetch -q --depth 1 "$CFA4_MAGNITUDE_REPO" "$CFA4_MAGNITUDE_GIT_COMMIT"
  git -C "$dest" checkout -q FETCH_HEAD
  [ "$(git -C "$dest" rev-parse HEAD)" = "$CFA4_MAGNITUDE_GIT_COMMIT" ] || { echo "commit mismatch" >&2; exit 1; }
  [ "$(git -C "$dest" rev-parse 'HEAD^{tree}')" = "$CFA4_MAGNITUDE_GIT_TREE" ] || { echo "tree mismatch" >&2; exit 1; }
  local sum
  sum="$(git -C "$dest" archive --format=tar HEAD | sha256sum | cut -d' ' -f1)"
  [ "$sum" = "$CFA4_MAGNITUDE_ARCHIVE_SHA256" ] || { echo "archive sha256 mismatch: $sum" >&2; exit 1; }
}

build_once() { # $1 = build dir; prints the binary sha256
  local dir="$1"
  fetch_source "$dir/src"
  (
    cd "$dir/src/inference"
    export RUSTUP_TOOLCHAIN="$CFA4_MAGNITUDE_RUST_TOOLCHAIN"
    export CARGO_TARGET_DIR="$dir/target"
    export RUSTFLAGS="--remap-path-prefix=$dir=/build"
    export SOURCE_DATE_EPOCH=0
    cargo build --locked --release -p "$CFA4_MAGNITUDE_CARGO_PACKAGE" >&2
  )
  sha256sum "$dir/target/release/$CFA4_MAGNITUDE_BINARY" | cut -d' ' -f1
}

a="$(build_once "$out/build-a")"
echo "build A sha256: $a"
install -D -m 0755 "$out/build-a/target/release/$CFA4_MAGNITUDE_BINARY" "$out/bin/$CFA4_MAGNITUDE_BINARY"
echo "installed: $out/bin/$CFA4_MAGNITUDE_BINARY"
if [ "$verify" = 1 ]; then
  b="$(build_once "$out/build-b")"
  echo "build B sha256: $b"
  if [ "$a" = "$b" ]; then echo "REPRODUCIBLE: yes"; else echo "REPRODUCIBLE: NO (binaries differ)"; exit 3; fi
fi

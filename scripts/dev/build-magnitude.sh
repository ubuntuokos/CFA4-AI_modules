#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the pinned Magnitude inference service OUTSIDE the CFA4 repository (plan D2, F2).
#   scripts/dev/build-magnitude.sh [--out DIR] [--verify-repro]
# - fetches only the pinned commit, checks commit, tree and `git archive` SHA-256 against
#   packaging/magnitude-version.env (a mismatch stops the build);
# - builds with `cargo build --locked --release` under the upstream's own toolchain;
# - --verify-repro builds twice, one after the other, in the SAME directory ($OUT/build,
#   paths also remapped) from a clean source and target, and compares the binary SHA-256.
#   Measured 2026-12-11: two DIFFERENT directories give different binaries (path-dependent
#   crate metadata), so the build path is part of the recipe. The result is printed, never assumed.
#   Measured 2026-12-12: even in the same directory two builds differ (build A 6c8eb04d..., build B
#   a7de42e2...). The build is NOT reproducible; owner decision 2026-12-12: continue and pin the
#   hash of the binary actually shipped (CFA4_MAGNITUDE_BINARY_SHA256) instead of claiming it.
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

build_once() { # $1 = build dir; prints the binary sha256 (clean source and target each time)
  local dir="$1"
  rm -rf "$dir/target"
  fetch_source "$dir/src"
  (
    cd "$dir/src/inference"
    export RUSTUP_TOOLCHAIN="$CFA4_MAGNITUDE_RUST_TOOLCHAIN"
    export CARGO_TARGET_DIR="$dir/target"
    # Like the upstream's own release build: no ambient flags, no target-cpu (baseline CPU),
    # DWARF stripped; plus path remapping so two build directories give the same binary.
    export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$dir=/build"$'\x1f'"-C"$'\x1f'"strip=debuginfo"
    # The native C/C++ sources embed absolute __FILE__ paths; rustc remapping does not reach them.
    export CFLAGS="-ffile-prefix-map=$dir=/build -fdebug-prefix-map=$dir=/build"
    export CXXFLAGS="$CFLAGS"
    export SOURCE_DATE_EPOCH=0
    cargo build --locked --release -p "$CFA4_MAGNITUDE_CARGO_PACKAGE" >&2
  )
  sha256sum "$dir/target/release/$CFA4_MAGNITUDE_BINARY" | cut -d' ' -f1
}

a="$(build_once "$out/build")"
cp "$out/build/target/release/$CFA4_MAGNITUDE_BINARY" "$out/$CFA4_MAGNITUDE_BINARY.a"
echo "build A sha256: $a"

# The service starts only from an "installation" (installation.json, bin/, runtime/,
# catalog/model-planner-inputs.bundle). The bundle holds GGUF headers of the pinned catalog
# repositories; making it is the ONLY network use besides the sources and crates, it happens
# here at build time (owner decision 2026-12-11), never at run time, and no weights are fetched.
make_installation() {
  local dir="$out/build" inst="$out/installation"
  local bundle="$out/catalog/model-planner-inputs.bundle"
  mkdir -p "$out/catalog" "$out/catalog-cache"
  if [ ! -s "$bundle" ]; then
    ( cd "$dir/src/inference"
      export RUSTUP_TOOLCHAIN="$CFA4_MAGNITUDE_RUST_TOOLCHAIN" CARGO_TARGET_DIR="$dir/target"
      cargo run --locked --release -p magnitude-service-catalog-tool -- build-bundle \
        --output "$bundle" --model-store "$out/catalog-store" --cache-root "$out/catalog-cache" >&2 )
  fi
  local sum; sum="$(sha256sum "$bundle" | cut -d' ' -f1)"
  echo "catalog bundle sha256: $sum"
  if [ -n "${CFA4_MAGNITUDE_CATALOG_BUNDLE_SHA256:-}" ] && [ "$sum" != "$CFA4_MAGNITUDE_CATALOG_BUNDLE_SHA256" ]; then
    echo "catalog bundle sha256 differs from packaging/magnitude-version.env" >&2; exit 1
  fi
  local bsum; bsum="$(sha256sum "$dir/target/release/$CFA4_MAGNITUDE_BINARY" | cut -d' ' -f1)"
  echo "binary sha256: $bsum"
  if [ -n "${CFA4_MAGNITUDE_BINARY_SHA256:-}" ] && [ "$bsum" != "$CFA4_MAGNITUDE_BINARY_SHA256" ]; then
    echo "binary sha256 differs from the pinned CFA4_MAGNITUDE_BINARY_SHA256 (the build is not reproducible)" >&2; exit 1
  fi
  rm -rf "$inst"; mkdir -p "$inst/bin" "$inst/runtime" "$inst/catalog"
  install -m 0755 "$dir/target/release/$CFA4_MAGNITUDE_BINARY" "$inst/bin/$CFA4_MAGNITUDE_BINARY"
  install -m 0644 "$bundle" "$inst/catalog/model-planner-inputs.bundle"
  local native
  native="$(env -i LD_LIBRARY_PATH= "$inst/bin/$CFA4_MAGNITUDE_BINARY" version --json | python3 -I -c 'import json,sys;print(json.load(sys.stdin)["native_build"])')"
  printf '{"schemaVersion":1,"nativeBuild":"%s"}\n' "$native" > "$inst/installation.json"
  echo "installation: $inst/installation.json (native build $native)"
}
make_installation
if [ "$verify" = 1 ]; then
  b="$(build_once "$out/build")"
  echo "build B sha256: $b"
  if [ "$a" = "$b" ]; then echo "REPRODUCIBLE: yes"; else echo "REPRODUCIBLE: NO (binaries differ)"; exit 3; fi
fi

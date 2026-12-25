#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Packaging of CFA4's local LLM (CFA4-DEV-OPENSET-LLM-002, LLM-F4): the worker `cfa4-llm-worker` and the engine
# that scripts/llm-engine/build.sh built. Writes one deterministic .deb, "cfa4-llm", that installs offline. It
# builds nothing, downloads nothing and carries no model.
#
#   packaging/linux/stage-llm.sh [--worker FILE] [--engine DIR] [--out DIR] [--env FILE]
#
#   --worker FILE   built with `cargo build --release --locked -p cfa4-llm-worker`
#                   (default: target/release/cfa4-llm-worker)
#   --engine DIR    the tree build.sh staged (default: target/llm-engine-package)
#   --out DIR       where stage/ and the .deb go (default: target/llm-package); must not exist
#   --env FILE      the engine pins (default: packaging/llm-engine-version.env)
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
envfile="$root/packaging/llm-engine-version.env"
worker="$root/target/release/cfa4-llm-worker" engine="$root/target/llm-engine-package" out="$root/target/llm-package"
fail() { echo "error: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
  case "$1" in
    --worker) worker="${2:?--worker needs a file}"; shift 2 ;;
    --engine) engine="${2:?--engine needs a directory}"; shift 2 ;;
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    --env) envfile="${2:?--env needs a file}"; shift 2 ;;
    -h | --help) sed -n '3,13p' "$0"; exit 0 ;;
    *) fail "unknown argument: $1" ;;
  esac
done
for tool in dpkg-deb sha256sum find du; do command -v "$tool" >/dev/null || fail "$tool is required"; done
[[ -r "$envfile" ]] || fail "cannot read $envfile"
epoch="$(grep -E '^CFA4_LLM_SOURCE_DATE_EPOCH=' "$envfile" | tail -n 1 | cut -d= -f2)"
[[ "$epoch" =~ ^[0-9]+$ ]] || fail "$envfile has no CFA4_LLM_SOURCE_DATE_EPOCH"
[[ -f "$worker" && -x "$worker" ]] || fail "$worker is not an executable file (build the worker first)"
lib="usr/lib/cfa4/llm-engine" doc="usr/share/doc/cfa4-llm-engine"
[[ -x "$engine/$lib/llama-server" ]] || fail "$engine has no engine (run scripts/llm-engine/build.sh first)"
[[ ! -e "$engine/$lib/libggml-vulkan.so" ]] || fail "$engine is a --vulkan measurement build; the product is CPU only"
for f in SHA256SUMS sbom.cdx.json LICENSE-llama.cpp LICENSE-openset-llm; do
  [[ -s "$engine/$doc/$f" ]] || fail "$engine has no $doc/$f"
done
(cd "$engine/$lib" && sha256sum --quiet --strict -c "$engine/$doc/SHA256SUMS" >&2) || fail "the engine does not match its SHA256SUMS"
[[ ! -e "$out" ]] || fail "$out exists; remove it first"
out="$(realpath -m -- "$out")"
export LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH="$epoch"

version="$(grep -m1 '^version *=' "$root/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
[[ -n "$version" ]] || fail "cannot find the workspace version"
stage="$out/stage"
mkdir -p "$stage/usr/lib/cfa4/ai" "$stage/usr/share/doc/cfa4-llm" "$stage/$lib" "$stage/$doc"
install -m755 "$worker" "$stage/usr/lib/cfa4/ai/cfa4-llm-worker"
strip "$stage/usr/lib/cfa4/ai/cfa4-llm-worker" 2>/dev/null || true
cp -a "$engine/$lib/." "$stage/$lib/"
cp -a "$engine/$doc/." "$stage/$doc/"

cat > "$stage/usr/share/doc/cfa4-llm/copyright" <<COPY
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: CFA4 local LLM
Source: https://github.com/ubuntuokos/CFA4-AI_modules

Files: /usr/lib/cfa4/ai/cfa4-llm-worker
Copyright: CFA4 contributors; the authors of the Rust crates compiled into it
License: GPL-3.0-or-later

Files: /$lib/*
Copyright: the llama.cpp, openset-llm, cpp-httplib and nlohmann/json authors
License: MIT
 The full texts and the list of components (sbom.cdx.json) are in /$doc/.
 The engine is built by CFA4 from pinned sources and runs as a separate, confined process. No model is included.
COPY

find "$stage" -print0 | xargs -0 touch -h -d "@$epoch"
depends="libc6, libgcc-s1, libstdc++6, libgomp1"
pk="$out/pkg"
cp -a "$stage" "$pk"
mkdir "$pk/DEBIAN"
cat > "$pk/DEBIAN/control" <<CTRL
Package: cfa4-llm
Version: $version-1
Architecture: amd64
Section: video
Priority: optional
Maintainer: ${CFA4_MAINTAINER:-CFA4 contributors}
Installed-Size: $(du -sk "$stage" | cut -f1)
Depends: $depends
Description: CFA4 local language model worker and CPU engine (optional)
 Runs a GGUF language model on the processor, as a confined separate process without network access. It contains
 no model and downloads nothing.
CTRL
touch -d "@$epoch" "$pk/DEBIAN" "$pk/DEBIAN/control"
deb="$out/cfa4-llm_${version}-1_amd64.deb"
dpkg-deb --root-owner-group -Zxz --build "$pk" "$deb" >/dev/null
rm -rf "$pk"
echo "staged in $stage"
echo "deb: $deb ($(stat -c %s "$deb") bytes)"

#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds CFA4's local LLM engine (`llama-server`; CPU, or with --vulkan also GPU) from the pinned sources in
# packaging/llm-engine-version.env (CFA4-DEV-OPENSET-LLM-002 4.1) and stages it with its licences, an SBOM and
# checksums. Portable: every x86-64 kernel variant is built and chosen at run time. No web UI, no HTTPS, no
# model. The donor's installers and prebuilt binaries are not used.
#
#   scripts/llm-engine/build.sh [--fork DIR] [--openset DIR] [--into DIR | --out DIR] [--env FILE] [--jobs N]
#   scripts/llm-engine/build.sh --vulkan [...]   the optional GPU engine (plan H14), a package of its own
#
#   --fork DIR      a git checkout that has the pinned fork commit (offline build); default: fetched once
#   --openset DIR   a git checkout that has the pinned openset-llm commit; default: fetched once
#   --out DIR       where the staged tree goes (default: target/llm-engine-package); must not exist
#   --vulkan        also build the Vulkan GPU back end and stage it as llm-engine-vulkan, apart from the CPU
#                   engine. Needs glslc, libvulkan-dev and spirv-headers. Default --out: target/llm-engine-vulkan.
#   --into DIR      add the files to the package tree DIR (usr/lib/cfa4/llm-engine, usr/share/doc/...)
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
envfile="$root/packaging/llm-engine-version.env"
fork="" openset="" out="" into="" jobs="$(nproc)" vulkan=OFF
fail() { echo "error: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
  case "$1" in
    --fork) fork="${2:?--fork needs a directory}"; shift 2 ;;
    --openset) openset="${2:?--openset needs a directory}"; shift 2 ;;
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    --into) into="${2:?--into needs a directory}"; shift 2 ;;
    --env) envfile="${2:?--env needs a file}"; shift 2 ;;
    --vulkan) vulkan=ON; shift ;;
    --jobs) jobs="${2:?--jobs needs a number}"; shift 2 ;;
    -h | --help) sed -n '3,18p' "$0"; exit 0 ;;
    *) fail "unknown argument: $1" ;;
  esac
done
[[ "$vulkan" == OFF ]] || command -v glslc >/dev/null || fail "glslc is required for --vulkan"
if [[ -z "$out" ]]; then
  out="$root/target/llm-engine-package"
  [[ "$vulkan" == OFF ]] || out="$root/target/llm-engine-vulkan"
fi
for tool in git tar sha256sum cmake c++ find; do command -v "$tool" >/dev/null || fail "$tool is required"; done
[[ -r "$envfile" ]] || fail "cannot read $envfile"
pin() { local line; line="$(grep -E "^$1=" "$envfile" | tail -n 1 || true)"; [[ -n "$line" ]] || fail "$envfile has no $1"; printf '%s' "${line#*=}"; }
if [[ -n "$into" ]]; then
  [[ -d "$into" ]] || fail "$into is not a directory"
  stage="$(realpath -- "$into")"
else
  [[ ! -e "$out" ]] || fail "$out exists; remove it first"
  stage="$(realpath -m -- "$out")"
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# source NAME PREFIX DIR: verify the pinned commit of DIR (fetching it when DIR is empty) and unpack it to $work/NAME.
source_tree() {
  local name="$1" prefix="$2" dir="$3" commit tree sha got
  commit="$(pin "${prefix}_COMMIT")" tree="$(pin "${prefix}_TREE")" sha="$(pin "${prefix}_ARCHIVE_SHA256")"
  if [[ -z "$dir" ]]; then
    dir="$work/$name.git"
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "$(pin "${prefix}_REPO")" "$commit"
  fi
  got="$(git -C "$dir" rev-parse --verify "$commit^{tree}")" || fail "$dir does not have commit $commit"
  [[ "$got" == "$tree" ]] || fail "$name: tree $got, expected $tree"
  git -C "$dir" -c core.autocrlf=false archive --format=tar "$commit" >"$work/$name.tar"
  got="$(sha256sum "$work/$name.tar" | cut -d' ' -f1)"
  [[ "$got" == "$sha" ]] || fail "$name: archive SHA-256 $got, expected $sha"
  mkdir "$work/$name"
  tar -xf "$work/$name.tar" -C "$work/$name"
}
source_tree fork CFA4_LLM_FORK "$fork"
source_tree openset CFA4_LLM_OPENSET "$openset"
src="$work/fork" donor="$work/openset"

# The donor's patches/apply.sh, on a plain tree: kernels into the CPU back end, then the patches in order.
cp "$donor"/kernels/* "$src/ggml/src/ggml-cpu/"
for patch in "$donor"/patches/0*.patch; do
  GIT_CEILING_DIRECTORIES="$work" git -C "$src" apply "$patch" || fail "cannot apply $(basename "$patch")"
done

export LC_ALL=C TZ=UTC
SOURCE_DATE_EPOCH="$(pin CFA4_LLM_SOURCE_DATE_EPOCH)"
export SOURCE_DATE_EPOCH
commit="$(pin CFA4_LLM_FORK_COMMIT)"
map="-ffile-prefix-map=$work=/llm-engine"
cmake -S "$src" -B "$work/build" \
  -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=ON \
  "-DCMAKE_C_FLAGS=$map" "-DCMAKE_CXX_FLAGS=$map" \
  -DCMAKE_BUILD_WITH_INSTALL_RPATH=ON "-DCMAKE_INSTALL_RPATH=\$ORIGIN" \
  -DGGML_NATIVE=OFF -DGGML_BACKEND_DL=ON -DGGML_CPU_ALL_VARIANTS=ON -DGGML_CCACHE=OFF \
  -DGGML_CUDA=OFF "-DGGML_VULKAN=$vulkan" -DGGML_RPC=OFF -DGGML_BLAS=OFF \
  -DLLAMA_BUILD_NUMBER=0 "-DLLAMA_BUILD_COMMIT=${commit:0:7}" \
  -DLLAMA_BUILD_SERVER=ON -DLLAMA_BUILD_TOOLS=ON -DLLAMA_BUILD_APP=OFF -DLLAMA_BUILD_TESTS=OFF \
  -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_UI=OFF -DLLAMA_USE_PREBUILT_UI=OFF -DLLAMA_OPENSSL=OFF \
  -DLLAMA_SUBPROCESS=OFF
# `ggml` pulls in the loadable CPU variants
cmake --build "$work/build" -j "$jobs" --target llama-server ggml

name=llm-engine
[[ "$vulkan" == OFF ]] || name=llm-engine-vulkan
lib="$stage/usr/lib/cfa4/$name" doc="$stage/usr/share/doc/cfa4-$name"
mkdir -p "$lib" "$doc"
cp -P "$work/build/bin/llama-server" "$work"/build/bin/*.so* "$lib/"
compgen -G "$lib/libggml-cpu-*.so" >/dev/null || fail "no CPU back end variant was built"
[[ "$vulkan" == OFF || -e "$lib/libggml-vulkan.so" ]] || fail "no Vulkan back end was built"
env -i "$lib/llama-server" --version >/dev/null 2>&1 || fail "the built engine does not start"

cp "$src/LICENSE" "$doc/LICENSE-llama.cpp"
cp "$donor/LICENSE" "$doc/LICENSE-openset-llm"
cp "$donor/NOTICE" "$doc/NOTICE-openset-llm"
cp "$src/licenses/LICENSE-jsonhpp" "$doc/LICENSE-nlohmann-json"
cp "$src/vendor/cpp-httplib/LICENSE" "$doc/LICENSE-cpp-httplib"

component() { printf '    {"type": "library", "name": "%s", "version": "%s", "licenses": [{"expression": "%s"}]}' "$@"; }
{
  printf '{\n  "bomFormat": "CycloneDX",\n  "specVersion": "1.5",\n  "version": 1,\n  "components": [\n'
  component llama.cpp-prismml "$commit" MIT; echo ,
  if [[ "$vulkan" == ON ]]; then component Vulkan-Headers system "Apache-2.0 OR MIT"; echo ,; fi
  component openset-llm "$(pin CFA4_LLM_OPENSET_COMMIT)" MIT; echo ,
  component cpp-httplib "vendored@${commit:0:7}" MIT; echo ,
  component nlohmann-json "vendored@${commit:0:7}" MIT; echo ,
  component stb_image "vendored@${commit:0:7}" "MIT OR Unlicense"; echo ,
  component miniaudio "vendored@${commit:0:7}" "Unlicense OR MIT-0"; echo ,
  component sha1-sha256 "vendored@${commit:0:7}" "LicenseRef-public-domain"; echo ,
  component xxhash "vendored@${commit:0:7}" BSD-2-Clause; echo ,
  component rotate-bits "vendored@${commit:0:7}" MIT; echo
  printf '  ]\n}\n'
} >"$doc/sbom.cdx.json"
(cd "$lib" && find . -type f -print0 | sort -z | xargs -0 sha256sum) >"$doc/SHA256SUMS"
echo "engine staged in $lib"

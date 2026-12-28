#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Packaging of CFA4's ONNX worker (https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-ONNX-WORKER-001.md, 7.2 and X6).
# Stages the built `cfa4-ai-onnx-worker` and, when asked, the CPU ONNX Runtime library, then writes a deterministic
# tar.gz and (with dpkg-deb) two .debs: "cfa4-onnx-worker" (the worker alone; it installs and starts without the
# library) and "cfa4-onnxruntime" (the pinned CPU library, MIT, only with --runtime). CUDA, TensorRT and MIGraphX
# libraries are never packaged: they come from the user's system. The build downloads nothing: --runtime takes an
# archive that was fetched beforehand, and its size and SHA-256 are checked against packaging/onnxruntime-version.env.
# With --into DIR it only adds the worker (and the library) to a package tree that package.sh stages (usr/lib/cfa4/ai,
# usr/lib/cfa4/onnxruntime-VERSION), which the tarball, the AppImage and the Flatpak bundle then carry; the Flatpak
# stays CPU only (plan Q4). Without it, it writes the standalone tar.gz and .debs described above.
#
#   packaging/linux/stage-onnx-worker.sh [--worker FILE] [--runtime ARCHIVE] [--out DIR | --into DIR] [--env FILE]
#
#   --worker FILE    the worker built with `cargo build --release --locked -p cfa4-ai-onnx-worker --features onnxruntime`
#                    (default: target/release/cfa4-ai-onnx-worker)
#   --runtime FILE   the onnxruntime-linux-x64-VERSION.tgz archive (optional; without it only the worker is staged)
#   --out DIR        where stage/, the tar.gz and the .debs go (default: target/onnx-worker-package); must not exist
#   --into DIR       add the files to the package tree DIR (usr/lib/cfa4/...) and stop: no tar.gz, no .deb
#   --env FILE       read the pins from FILE instead of packaging/onnxruntime-version.env (tests)
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
envfile="$root/packaging/onnxruntime-version.env"
worker="$root/target/release/cfa4-ai-onnx-worker" runtime="" out="$root/target/onnx-worker-package" into=""
fail() { echo "error: $*" >&2; exit 1; }
usage() { sed -n '3,19p' "$0"; }
while [ $# -gt 0 ]; do
  case "$1" in
    --worker) worker="${2:?--worker needs a file}"; shift 2 ;;
    --runtime) runtime="${2:?--runtime needs a file}"; shift 2 ;;
    --out) out="${2:?--out needs a directory}"; shift 2 ;;
    --into) into="${2:?--into needs a directory}"; shift 2 ;;
    --env) envfile="${2:?--env needs a file}"; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done
worker="$(realpath -m -- "$worker")" out="$(realpath -m -- "$out")"
[[ -z "$into" ]] || into="$(realpath -m -- "$into")"
[[ -z "$runtime" ]] || runtime="$(realpath -m -- "$runtime")"
for tool in tar gzip sha256sum find; do command -v "$tool" >/dev/null || fail "$tool is required"; done
[[ -r "$envfile" ]] || fail "cannot read $envfile"
pin() { local line; line="$(grep -E "^$1=" "$envfile" | tail -n 1 || true)"; [[ -n "$line" ]] || fail "$envfile has no $1"; printf '%s' "${line#*=}"; }
ort_ver="$(pin CFA4_ONNXRUNTIME_VERSION)" epoch="$(pin CFA4_ONNXRUNTIME_SOURCE_DATE_EPOCH)"
[[ -f "$worker" && -x "$worker" ]] || fail "$worker is not an executable file (build the worker first)"
[[ -n "$into" || ! -e "$out" ]] || fail "$out exists; remove it first"
[[ -z "$into" || -d "$into" ]] || fail "$into is not a directory"

worker_ver="$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/crates/ai-onnx-worker/Cargo.toml" | head -n 1)"
[[ -n "$worker_ver" ]] || worker_ver="$(grep -m1 '^version' "$root/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
[[ -n "$worker_ver" ]] || fail "cannot find the worker version"
wname="cfa4-onnx-worker" rname="cfa4-onnxruntime"
if [[ -n "$into" ]]; then stage="$into"; else stage="$out/stage"; fi
ai="usr/lib/cfa4/ai" rt="usr/lib/cfa4/onnxruntime-$ort_ver"
mkdir -p "$stage/$ai" "$stage/usr/share/doc/$wname"
export LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH="$epoch"

# The worker runs by its protocol alone: a shutdown line must answer `ready` and exit 0 (no library needed).
ready="$(printf '{"type":"shutdown"}\n' | env -i "$worker")" || fail "the worker did not exit 0 on shutdown"
[[ "$ready" == *'"type":"ready"'* ]] || fail "the worker did not announce ready: $ready"
if env -u LD_LIBRARY_PATH ldd "$worker" 2>/dev/null | grep -q 'not found'; then
  env -u LD_LIBRARY_PATH ldd "$worker" | grep 'not found' >&2
  fail "the worker misses libraries"
fi
install -Dm755 "$worker" "$stage/$ai/cfa4-ai-onnx-worker"
strip "$stage/$ai/cfa4-ai-onnx-worker" 2>/dev/null || true

cat > "$stage/usr/share/doc/$wname/copyright" <<COPY
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: CFA4 ONNX worker
Source: https://github.com/ubuntuokos/CFA4-AI_modules

Files: /$ai/cfa4-ai-onnx-worker
Copyright: CFA4 contributors; the authors of the Rust crates compiled into it (tract, ort and others)
License: GPL-3.0-or-later
 The worker is an optional separate process; CFA4 starts without it. It loads ONNX Runtime at run time from
 ORT_DYLIB_PATH and never downloads a library or a model. The crate licences are in the CFA4 package
 (THIRD-PARTY-LICENSES.txt).
COPY

if [[ -n "$runtime" ]]; then
  arch_sha="$(pin CFA4_ONNXRUNTIME_ARCHIVE_SHA256)" arch_bytes="$(pin CFA4_ONNXRUNTIME_ARCHIVE_BYTES)"
  lib_path="$(pin CFA4_ONNXRUNTIME_LIB_PATH)" lib_sha="$(pin CFA4_ONNXRUNTIME_LIB_SHA256)" lib_bytes="$(pin CFA4_ONNXRUNTIME_LIB_BYTES)"
  [[ -f "$runtime" ]] || fail "cannot read $runtime"
  [[ "$(stat -c %s "$runtime")" == "$arch_bytes" ]] || fail "$runtime is not $arch_bytes bytes (the pinned archive)"
  [[ "$(sha256sum "$runtime" | cut -d' ' -f1)" == "$arch_sha" ]] || fail "$runtime does not match the pinned SHA-256"
  top="${lib_path%%/*}"
  mkdir -p "$stage/$rt/lib" "$stage/$rt/LICENSES" "$stage/usr/share/doc/$rname"
  tar -xzOf "$runtime" "$lib_path" > "$stage/$rt/lib/$(basename "$lib_path")" || fail "$lib_path is not in the archive"
  [[ "$(stat -c %s "$stage/$rt/lib/$(basename "$lib_path")")" == "$lib_bytes" ]] || fail "the library has the wrong size"
  [[ "$(sha256sum "$stage/$rt/lib/$(basename "$lib_path")" | cut -d' ' -f1)" == "$lib_sha" ]] || fail "the library does not match the pinned SHA-256"
  chmod 755 "$stage/$rt/lib/$(basename "$lib_path")"
  tar -xzOf "$runtime" "$top/LICENSE" > "$stage/$rt/LICENSES/onnxruntime-LICENSE.txt" || fail "no LICENSE in the archive"
  tar -xzOf "$runtime" "$top/ThirdPartyNotices.txt" > "$stage/$rt/LICENSES/onnxruntime-ThirdPartyNotices.txt" || fail "no ThirdPartyNotices.txt in the archive"
  # What the launcher gives the worker: the pinned library (the path is relative to this file's directory, so it holds
  # under /usr, /app (Flatpak) and an AppImage mount alike) and its hash.
  cat > "$stage/$rt/RUNTIME.env" <<ENV
ORT_DYLIB_PATH=lib/$(basename "$lib_path")
ORT_DYLIB_SHA256=$lib_sha
ENV
  cat > "$stage/$rt/BUILDINFO.json" <<JSON
{"name":"onnxruntime","version":"$ort_ver","provider":"cpu","licence":"$(pin CFA4_ONNXRUNTIME_LICENSE)","source":"$(pin CFA4_ONNXRUNTIME_URL)","archive_sha256":"$arch_sha","library":"$lib_path","library_sha256":"$lib_sha"}
JSON
  cat > "$stage/usr/share/doc/$rname/copyright" <<COPY
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: ONNX Runtime
Source: $(pin CFA4_ONNXRUNTIME_URL)

Files: /$rt/*
Copyright: Microsoft Corporation
License: MIT
 The full texts are in /$rt/LICENSES/ (onnxruntime-LICENSE.txt, onnxruntime-ThirdPartyNotices.txt). CPU library only:
 no CUDA, TensorRT or MIGraphX library is packaged; those come from the user's system. The provenance is in
 /$rt/BUILDINFO.json.
COPY
fi

# A hash list of the staged files, then everything gets the pinned time.
if [[ -n "$into" ]]; then
  (cd "$stage" && find "$ai" -type f ! -name SHA256SUMS -print0 | LC_ALL=C sort -z | xargs -0 sha256sum > "$ai/SHA256SUMS")
  echo "added the worker$([[ -z "$runtime" ]] || echo " and ONNX Runtime $ort_ver") to $stage"
  exit 0
fi
(cd "$stage" && find . -type f ! -name SHA256SUMS -print0 | LC_ALL=C sort -z | xargs -0 sha256sum > "$ai/SHA256SUMS")
find "$stage" -print0 | xargs -0 touch -h -d "@$epoch"

dirs=("$ai" "usr/share")
[[ -z "$runtime" ]] || dirs+=("$rt")
tgz="$out/cfa4-onnx-worker-$worker_ver-x86_64.tar.gz"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$epoch" -C "$stage" -cf - "${dirs[@]}" | gzip -n -9 > "$tgz"

debs=()
if command -v dpkg-deb >/dev/null; then
  build_deb() { # name version dir... (each package gets its own tree of the staged files)
    local name="$1" ver="$2" desc="$3" deps="$4"; shift 4
    local pk="$out/pkg-$name"
    mkdir -p "$pk/DEBIAN"
    local d
    for d in "$@"; do mkdir -p "$pk/$(dirname "$d")"; cp -a "$stage/$d" "$pk/$d"; done
    cat > "$pk/DEBIAN/control" <<CTRL
Package: $name
Version: $ver-1
Architecture: amd64
Section: video
Priority: optional
Maintainer: ${CFA4_MAINTAINER:-CFA4 contributors}
Installed-Size: $(du -sk "$pk" | cut -f1)
Depends: $deps
$desc
CTRL
    find "$pk" -print0 | xargs -0 touch -h -d "@$epoch"
    local deb="$out/${name}_${ver}-1_amd64.deb"
    dpkg-deb --root-owner-group -Zxz --build "$pk" "$deb" > /dev/null
    debs+=("$deb")
  }
  build_deb "$wname" "$worker_ver" "Recommends: $rname
Description: CFA4 ONNX worker (optional AI process)
 Runs ONNX models for CFA4 as a separate process. It installs and starts without ONNX Runtime; the CPU library is in
 $rname, a GPU library comes from the user's system. It downloads nothing." "libc6, libstdc++6" "$ai" "usr/share/doc/$wname"
  if [[ -n "$runtime" ]]; then
    build_deb "$rname" "$ort_ver" "Description: ONNX Runtime $ort_ver CPU library for the CFA4 ONNX worker
 The pinned Microsoft release (MIT), checked against its SHA-256. No GPU library is included." "libc6, libstdc++6" "$rt" "usr/share/doc/$rname"
  fi
fi
echo "staged in $stage"
echo "tar.gz: $tgz ($(stat -c %s "$tgz") bytes)"
for d in "${debs[@]}"; do echo "deb:    $d ($(stat -c %s "$d") bytes)"; done

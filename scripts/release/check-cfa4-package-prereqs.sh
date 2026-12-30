#!/usr/bin/env bash
# Read-only CFA4 Ubuntu 26.04 AMD64 packaging prerequisites: no builds/downloads.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
FORMATS="deb tar"
if (( $# )); then
  if [[ $# == 2 && "$1" == "--formats" ]]; then
    FORMATS="$2"
  else
    echo "Usage: $0 [--formats 'deb tar restricted']" >&2
    exit 2
  fi
fi
if [[ -z "$FORMATS" ]]; then
  echo "error: no CFA4 package formats requested" >&2
  exit 2
fi
set -f
for format in $FORMATS; do
  case "$format" in
    deb|tar|restricted) ;;
    *) echo "error: unsupported CFA4 package format: $format" >&2; exit 2 ;;
  esac
done
has() { case " $FORMATS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

bash "$ROOT/scripts/ci/require-ubuntu-2604.sh"
missing=0
fail() { echo "MISSING: $*" >&2; missing=$((missing + 1)); }
check_command() {
  if command -v "$1" >/dev/null 2>&1; then
    echo "OK: $1"
  else
    fail "reviewed tool '$1' is not installed"
  fi
}

for tool in tar python3 sha256sum; do
  check_command "$tool"
done
if has tar || has deb; then
  for tool in cargo rustc install strip sed; do
    check_command "$tool"
  done
fi
if has tar || has deb; then
  # The release build links the system GStreamer (ADR 0002 step 6): its development files.
  check_command pkg-config
  for module in gstreamer-1.0 gstreamer-base-1.0 gstreamer-app-1.0 gstreamer-video-1.0 gstreamer-pbutils-1.0; do
    if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists "$module"; then
      echo "OK: $module"
    else
      fail "$module development files are missing (apt: libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev)"
    fi
  done
fi
# CFA4's FFmpeg (ADR 0005 step 4; version in packaging/ffmpeg-version.env) ships in every format; it
# is built beforehand by scripts/dev/build-ffmpeg.sh (never here) and staged by
# packaging/linux/stage-ffmpeg.sh.
# shellcheck source=packaging/ffmpeg-version.env
. "$ROOT/packaging/ffmpeg-version.env"
ffmpeg_build="${CFA4_FFMPEG_BUILD:-/opt/cfa4/ffmpeg-$CFA4_FFMPEG_VERSION}"
check_ffmpeg_build() {
  local build="$1" hint="$2"
  if [[ -x "$build/bin/ffmpeg" && -s "$build/lib/pkgconfig/libavcodec.pc" && -s "$build/share/doc/ffmpeg/BUILDINFO" ]]; then
    echo "OK: FFmpeg build $build"
  else
    fail "FFmpeg $CFA4_FFMPEG_VERSION build missing or incomplete in $build (run scripts/dev/build-ffmpeg.sh$hint)"
  fi
}
if has tar || has deb || has restricted; then
  for tool in readelf patchelf ldd dpkg-query; do
    check_command "$tool"
  done
  check_ffmpeg_build "$ffmpeg_build" ""
fi
if has restricted; then
  check_ffmpeg_build "$ffmpeg_build-restricted" " --restricted"
fi
if has deb || has restricted; then
  # Only the pinned nfpm (packaging/linux/nfpm.lock): hash first, then version.
  if nfpm_path="$(bash "$ROOT/packaging/linux/check-nfpm.sh")"; then
    echo "OK: pinned nfpm $nfpm_path"
  else
    fail "the pinned nfpm (packaging/linux/nfpm.lock; build it with scripts/release/install-nfpm.sh)"
  fi
  check_command dpkg-deb
fi
if (( missing )); then
  echo "CFA4 local package build BLOCKED: $missing missing prerequisite(s)." >&2
  echo "No dependencies were installed and no packages were built." >&2
  exit 2
fi
echo "PASS_PREREQUISITES_ONLY: reviewed local CFA4 Ubuntu 26.04 AMD64 tools detected."
echo "RELEASE HOLD: actual builds, install/runtime tests and legal approval remain separate."

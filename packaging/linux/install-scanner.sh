#!/usr/bin/env bash
# SkillSpector scanner installer shipped with CFA4 (SKILLEVALUATOR-001, PK-2; plan 15.4–15.5).
# Never run by the package itself: the user asks for it (docs/development/skillspector.md). No sudo, nothing
# is written outside the user's data directory. Every input is hash-checked: the SkillSpector source (SHA-256 of
# `git archive` at the pinned commit), its dependencies and its build tools (`--require-hashes`).
#
#   install-scanner                       online: fetch the pinned commit with git and install
#   install-scanner --source-archive F    online dependencies, source from a tar made by `git archive`
#   install-scanner --wheelhouse DIR      offline: only what `--prepare-wheelhouse` put in DIR; no network, no fallback
#   install-scanner --prepare-wheelhouse DIR   (needs network) download wheels and the source into DIR
#   install-scanner --remove VERSION      delete a scanner this installer created
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
die() { printf '%s\n' "install-scanner: $*" >&2; exit "${2:-1}"; }

# Pinned data: installed package (usr/share/cfa4/skills/scanner), else a checkout.
data="${CFA4_SCANNER_DATA:-}"
if [[ -z "$data" ]]; then
  for d in "$here/../../../share/cfa4/skills/scanner" "$here/../../docs/development/skillevaluator"; do
    [[ -f "$d/skillspector-version.env" ]] && { data="$d"; break; }
  done
fi
[[ -n "$data" && -f "$data/skillspector-version.env" ]] || die "the pinned scanner data (skillspector-version.env) was not found" 2
# shellcheck disable=SC1091
source "$data/skillspector-version.env"
lock="$data/skillspector-$SKILLSPECTOR_VERSION.lock"
build_lock="$data/skillspector-$SKILLSPECTOR_VERSION.build.lock"
[[ -f "$lock" && -f "$build_lock" ]] || die "the hash-locked dependency files are missing in $data" 2
[[ "$SKILLSPECTOR_SOURCE_SHA256" =~ ^[0-9a-f]{64}$ ]] || die "the pinned source hash is malformed" 2

mode=online; wheelhouse=''; archive=''; remove=''
while (($#)); do
  case "$1" in
    --wheelhouse) mode=offline; wheelhouse="${2:?--wheelhouse needs a directory}"; shift 2 ;;
    --prepare-wheelhouse) mode=prepare; wheelhouse="${2:?--prepare-wheelhouse needs a directory}"; shift 2 ;;
    --source-archive) archive="${2:?--source-archive needs a file}"; shift 2 ;;
    --remove) mode=remove; remove="${2:?--remove needs a version}"; shift 2 ;;
    -h|--help) sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown argument: $1" 2 ;;
  esac
done

if [[ -n "${CFA4_SKILLSPECTOR_HOME-}" ]]; then tool_home="$CFA4_SKILLSPECTOR_HOME"
else tool_home="${XDG_DATA_HOME:-${HOME:?HOME is not set}/.local/share}/cfa4/tools"; fi
marker=".cfa4-managed"

if [[ "$mode" == remove ]]; then
  [[ "$remove" =~ ^[0-9]+(\.[0-9]+){1,3}$ ]] || die "not a version: $remove" 2
  target="$tool_home/skillspector/$remove"
  [[ -f "$target/$marker" && ! -L "$target" ]] || die "$target was not created by this installer; refusing to remove it"
  rm -rf -- "$target"
  printf 'removed %s\n' "$target"
  exit 0
fi

py="${CFA4_SKILLSPECTOR_PYTHON:-python3}"
"$py" -c "import sys; lo=tuple(map(int,'$SKILLSPECTOR_PYTHON_MIN'.split('.'))); hi=tuple(map(int,'$SKILLSPECTOR_PYTHON_MAX_EXCLUSIVE'.split('.'))); raise SystemExit(0 if lo <= sys.version_info[:2] < hi else 1)" \
  || die "SkillSpector $SKILLSPECTOR_VERSION needs Python $SKILLSPECTOR_PYTHON_MIN up to (not including) $SKILLSPECTOR_PYTHON_MAX_EXCLUSIVE" 2

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
src_name="skillspector-$SKILLSPECTOR_VERSION-source.tar"

# The pinned source as a verified tar at $1.
fetch_source() {
  local out="$1"
  if [[ -n "$archive" ]]; then cp -- "$archive" "$out"
  elif [[ "$mode" == offline ]]; then
    [[ -f "$wheelhouse/$src_name" ]] || die "$wheelhouse/$src_name is missing (offline mode never downloads)"
    cp -- "$wheelhouse/$src_name" "$out"
  else
    command -v git >/dev/null 2>&1 || die "git is required to fetch the pinned commit (or give --source-archive)" 2
    git init -q "$work/git"
    git -C "$work/git" fetch -q --depth 1 "$SKILLSPECTOR_SOURCE_URL" "$SKILLSPECTOR_COMMIT"
    git -C "$work/git" archive --format=tar "$SKILLSPECTOR_COMMIT" >"$out"
  fi
  local got; got="$(sha256sum -- "$out" | cut -d' ' -f1)"
  [[ "$got" == "$SKILLSPECTOR_SOURCE_SHA256" ]] || die "the SkillSpector source does not match the pinned SHA-256 (got $got)"
}

if [[ "$mode" == prepare ]]; then
  mkdir -p -- "$wheelhouse"
  "$py" -m venv "$work/dl"
  "$work/dl/bin/python" -m pip download --disable-pip-version-check --require-hashes -r "$build_lock" -r "$lock" -d "$wheelhouse"
  fetch_source "$work/$src_name"
  cp -- "$work/$src_name" "$wheelhouse/$src_name"
  (cd "$wheelhouse" && rm -f SHA256SUMS && sha256sum -- * >"$work/SHA256SUMS" && mv -- "$work/SHA256SUMS" SHA256SUMS)
  printf 'wheelhouse ready in %s (offline: install-scanner --wheelhouse %s)\n' "$wheelhouse" "$wheelhouse"
  exit 0
fi

pipopts=(--disable-pip-version-check --require-hashes)
if [[ "$mode" == offline ]]; then
  [[ -d "$wheelhouse" ]] || die "$wheelhouse is not a directory"
  pipopts+=(--no-index --find-links "$wheelhouse")
fi

root="$tool_home/skillspector/$SKILLSPECTOR_VERSION"
venv="$root/venv"
cli="$venv/bin/skillspector"
if [[ -x "$cli" ]]; then
  out="$("$cli" --version)"
  [[ "$out" == *"$SKILLSPECTOR_VERSION"* ]] || die "refusing to replace an unexpected CLI at $cli"
  printf '%s\n' "$out"; exit 0
fi
[[ ! -e "$venv" ]] || die "an incomplete or unexpected venv exists at $venv; refusing to modify it"

fetch_source "$work/$src_name"
mkdir -p "$work/src"
tar -xf "$work/$src_name" --no-same-owner --no-same-permissions -C "$work/src"

mkdir -p -- "$root"
created=0
cleanup() { rm -rf -- "$work"; if [[ "$created" == 1 ]]; then rm -rf -- "$venv" "$root/$marker"; fi; }
trap cleanup EXIT
created=1
"$py" -m venv "$venv"
"$venv/bin/python" -m pip install "${pipopts[@]}" -r "$build_lock"
"$venv/bin/python" -m pip install "${pipopts[@]}" -r "$lock"
"$venv/bin/python" -m pip install --disable-pip-version-check --no-index --no-build-isolation --no-deps "$work/src"
"$venv/bin/python" -m pip check
out="$("$cli" --version)"
[[ "$out" == *"$SKILLSPECTOR_VERSION"* ]] || die "the installed CLI does not match the pinned version: $out"
printf '%s %s\n' "$SKILLSPECTOR_VERSION" "$SKILLSPECTOR_SOURCE_SHA256" >"$root/$marker"
created=0
printf '%s\n' "$out"

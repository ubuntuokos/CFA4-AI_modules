#!/usr/bin/env bash
set -eo pipefail

version='2.13.7'
# SkillSpector is not published on PyPI; install the v2.13.7 tag from GitHub, pinned by commit.
# Its dependencies come from the hash-locked file and are installed with --require-hashes.
commit='c323ad4c43e3c8f2de051572cc25b2711d11e648'
source="git+https://github.com/NVIDIA/SkillSpector.git@$commit"
python_bin='python3'

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
lock_file="${CFA4_SKILLSPECTOR_LOCK:-$script_dir/../../docs/development/skillevaluator/skillspector-$version.lock}"

if [[ -n "${CFA4_SKILLSPECTOR_HOME-}" ]]; then
    tool_home="$CFA4_SKILLSPECTOR_HOME"
else
    data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
    tool_home="$data_home/cfa4/tools"
fi

venv="$tool_home/skillspector/$version/venv"
cli="$venv/bin/skillspector"

if ! "$python_bin" -c 'import sys; raise SystemExit(0 if (3, 12) <= sys.version_info[:2] < (3, 15) else 1)'; then
    printf '%s\n' "SkillSpector $version requires Python 3.12, 3.13, or 3.14." >&2
    exit 2
fi

if [[ ! -f "$lock_file" ]]; then
    printf '%s\n' "Hash-locked dependency file is missing: $lock_file" >&2
    exit 2
fi

if [[ -x "$cli" ]]; then
    version_output=$("$cli" --version)
    if [[ "$version_output" == *"$version"* ]]; then
        printf '%s\n' "$version_output"
        exit 0
    fi
    printf '%s\n' "Refusing to replace an existing CLI at $cli." >&2
    exit 1
fi

if [[ -e "$venv" ]]; then
    printf '%s\n' "An incomplete or unexpected venv exists at $venv; refusing to modify it." >&2
    exit 1
fi

if ! command -v git >/dev/null 2>&1; then
    printf '%s\n' 'git is required to install SkillSpector from its pinned GitHub commit.' >&2
    exit 2
fi

mkdir -p "$(dirname "$venv")"
"$python_bin" -m venv "$venv"
# Remove only the venv this run created if the installation does not finish.
installed=0
trap 'if [[ "$installed" != 1 ]]; then rm -rf -- "$venv"; fi' EXIT
"$venv/bin/python" -m pip install --disable-pip-version-check --require-hashes -r "$lock_file"
"$venv/bin/python" -m pip install --disable-pip-version-check --no-deps "skillspector @ $source"
"$venv/bin/python" -m pip check
version_output=$("$cli" --version)
if [[ "$version_output" != *"$version"* ]]; then
    printf '%s\n' "Installed CLI version does not match pinned version $version: $version_output" >&2
    exit 1
fi
installed=1
printf '%s\n' "$version_output"

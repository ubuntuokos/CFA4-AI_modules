"""CFA4-DEV-RULES-BEFEJEZES-001, 3rd stage: scripts/ci/rules_guard.py (R5.11, R4.5, R5.6, R5.1, R6.4)."""

from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import time
from pathlib import Path
from types import ModuleType

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "ci" / "rules_guard.py"


def _mod() -> ModuleType:
    spec = importlib.util.spec_from_file_location("rules_guard", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def _git_env() -> dict[str, str]:
    """No inherited GIT_* variable may point the fixture's git at the caller's repository or index."""
    return {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}


def _repo(path: Path, files: dict[str, str | bytes]) -> Path:
    subprocess.run(["git", "init", "-q", str(path)], check=True, env=_git_env())
    for name, content in files.items():
        file = path / name
        file.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, bytes):
            file.write_bytes(content)
        else:
            file.write_text(content, encoding="utf-8")
    subprocess.run(["git", "-C", str(path), "add", "-A"], check=True, env=_git_env())
    return path


def _rules(path: Path) -> list[str]:
    return [f.rule for f in _mod().run(path)]


def test_clean_repository_passes(tmp_path: Path) -> None:
    repo = _repo(
        tmp_path,
        {
            "packaging/ffmpeg-version.env": "CFA4_FFMPEG_PREBUILT_REPO=ubuntuokos/CFA--ffmpeg\n",
            "scripts/dev/fetch-ffmpeg.sh": 'base_url="https://github.com/${CFA4_FFMPEG_PREBUILT_REPO}/releases/download/${tag}"\n'
            + "curl -LO https://ffmpeg.org/releases/ffmpeg-snapshot.tar.bz2\n"
            + "curl -LO https://github.com/FFmpeg/FFmpeg/archive/refs/heads/master.tar.gz\n",
            "README.md": 'gh release download "$TAG" -R ubuntuokos/CFA--ffmpeg\n',
            ".github/workflows/ci.yml": "jobs:\n  a:\n    runs-on: ubuntu-26.04\n    strategy:\n      matrix:\n        os: [ubuntu-26.04, ubuntu-24.04]\n",
            "docs/x.md": "We never use conda install here.\n",
        },
    )
    assert _rules(repo) == []
    assert _mod().main(["rules_guard.py", str(repo)]) == 0


@pytest.mark.parametrize(
    "line",
    [
        'base_url="https://github.com/ubuntuokos/CFA4-editor/releases/download/${tag}"',
        "curl -LO https://github.com/someone/ffmpeg-builds/releases/download/v1/ffmpeg.tar.xz",
        "curl -LO https://github.com/ubuntuokos/CFA--ffmpeg/releases/latest/download/cfa4-ffmpeg.tar.xz",
        'gh release download "$TAG" -R ubuntuokos/CFA4-editor -p "cfa4-ffmpeg-*"',
        "gh release download -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*'",
        "gh release download -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*' > /tmp/ffmpeg.log",
        "gh release download -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*' 2>&1 | tee log",
        "gh release download -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*' # pinned elsewhere",
        "gh release download latest -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*'",
        "curl -LO https://github.com/${CFA4_FFMPEG_PREBUILT_REPO}/releases/latest/download/cfa4-ffmpeg.tar.xz",
        "curl -LO https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz",
        "curl -LO https://github.com/other/ffmpeg-builds/raw/main/ffmpeg-linux.tar.xz",
        "curl -L -O https://ffmpeg.org/releases/ffmpeg-snapshot.tar.bz2"
        " -O https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz",
        "gh release download -R ubuntuokos/CFA--ffmpeg -D '/tmp/ffmpeg cache' -p 'cfa4-ffmpeg-*'",
        "curl -LO \\\n  https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz",
        "gh release download \\\n  -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*'",
        "gh release download -D '/tmp/ffmpeg cache >log' -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*'",
        "curl -LO https://github.com/ubuntuokos/CFA--ffmpeg/releases/lat\\\nest/download/cfa4-ffmpeg.tar.xz",
        "if ! curl -LO https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz; then exit 1; fi",
        'out="$(curl -fsSL https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz)"',
        'out="$(curl -fsSL "https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz")"',
        "gh release download v1 -R ubuntuokos/CFA--ffmpeg && gh release download -R ubuntuokos/CFA--ffmpeg -p 'x-*'",
        'out="$(printf \'%s\' "\\"")"; curl -LO https://example.org/ffmpeg.tar.xz',
        "bash -c 'gh release download v1 -R ubuntuokos/CFA4-editor -p \"cfa4-ffmpeg-*\"'",
        "bash -c 'gh release download v1 -R ubuntuokos/CFA4-editor -p \"*.tar.xz\"'",
    ],
)
def test_ffmpeg_from_another_source_fails(tmp_path: Path, line: str) -> None:
    repo = _repo(tmp_path, {"scripts/dev/fetch-ffmpeg.sh": line + "\n"})
    assert _rules(repo) == ["R5.11"]


@pytest.mark.parametrize(
    "line",
    [
        "gh release download v1 > /tmp/ffmpeg.log -R ubuntuokos/CFA--ffmpeg",
        "gh release download v1 2>&1 -R ubuntuokos/CFA--ffmpeg -D '/tmp/ffmpeg cache'",
        "gh release download v1 \\\n  -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*'",
        "curl -LO \\\n  https://ffmpeg.org/releases/ffmpeg-snapshot.tar.bz2",
        "gh release download v1#fix -R ubuntuokos/CFA--ffmpeg",
        "gh release download v1 -p cfa4-ffmpeg\\ #archive -R ubuntuokos/CFA--ffmpeg",
        "# curl -LO https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz",
        "echo curl https://example.org/ffmpeg.tar.xz",
        "# curl https://github.com/other/ffmpeg-builds/releases/download/v1/ffmpeg.tar.xz",
        'echo "if curl https://example.org/ffmpeg.tar.xz"',
        "gh release download v1 -R ubuntuokos/CFA--ffmpeg && echo 'gh release download finished'",
    ],
)
def test_pinned_ffmpeg_download_passes(tmp_path: Path, line: str) -> None:
    repo = _repo(tmp_path, {"scripts/dev/fetch-ffmpeg.sh": line + "\n"})
    assert _rules(repo) == []


@pytest.mark.parametrize("env", [None, "CFA4_FFMPEG_PREBUILT_REPO=ubuntuokos/CFA4-editor\n"])
def test_repo_variable_must_point_to_the_ffmpeg_home(tmp_path: Path, env: str | None) -> None:
    files: dict[str, str | bytes] = {
        "scripts/dev/fetch-ffmpeg.sh": 'gh release download "$TAG" -R "$CFA4_FFMPEG_PREBUILT_REPO"\n'
    }
    if env is not None:
        files["packaging/ffmpeg-version.env"] = env
    assert _rules(_repo(tmp_path, files)) == ["R5.11"]


def test_single_line_workflow_run_is_a_command(tmp_path: Path) -> None:
    run = "      - run: curl -LO https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz\n"
    echo = '      - run: echo "curl https://example.org/ffmpeg.tar.xz"\n'
    assert _rules(_repo(tmp_path / "a", {".github/workflows/x.yml": "jobs:\n  a:\n    steps:\n" + run})) == ["R5.11"]
    assert _rules(_repo(tmp_path / "b", {".github/workflows/x.yml": "jobs:\n  a:\n    steps:\n" + echo})) == []


def test_deeply_nested_substitution_does_not_crash(tmp_path: Path) -> None:
    line = "x=" + '"$(' * 3000 + "echo" + ')"' * 3000 + "\n"
    assert _rules(_repo(tmp_path, {"scripts/dev/fetch-ffmpeg.sh": line})) == []


def test_quoted_yaml_run_is_a_command(tmp_path: Path) -> None:
    run = "      - run: 'gh release download v1 -R ubuntuokos/CFA4-editor -p \"cfa4-ffmpeg-*\"'\n"
    assert _rules(_repo(tmp_path, {".github/workflows/x.yml": "jobs:\n  a:\n    steps:\n" + run})) == ["R5.11"]


def test_continued_conda_command_fails(tmp_path: Path) -> None:
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": "conda \\\n  install numpy\n"})) == ["R5.6"]


def test_conda_in_a_text_file_between_2_and_5_mib_fails(tmp_path: Path) -> None:
    script = "#" * (3 * 1024 * 1024) + "\nconda install numpy\n"
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": script})) == ["R5.6"]


def test_other_release_downloads_are_not_ffmpeg(tmp_path: Path) -> None:
    repo = _repo(
        tmp_path, {"ci.sh": "curl -LO https://github.com/EmbarkStudios/cargo-deny/releases/download/0.20.2/x.tar.gz\n"}
    )
    assert _rules(repo) == []


def test_new_font_file_fails_unless_allowed(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"assets/fonts/Old.ttf": b"\0font", "assets/New.otf": b"\0font"})
    assert sorted(_rules(repo)) == ["R4.5", "R4.5"]
    (repo / "scripts/ci").mkdir(parents=True)
    (repo / "scripts/ci/rules_guard_allow.txt").write_text("R4.5 assets/fonts/*.ttf  # inherited\n", encoding="utf-8")
    assert [f.path for f in _mod().run(repo)] == ["assets/New.otf"]


@pytest.mark.parametrize(
    ("name", "content"),
    [
        ("environment.yml", "name: x\n"),
        ("scripts/setup.sh", "conda create -n cfa4 python=3.12\n"),
        (".github/workflows/x.yml", "      - uses: conda-incubator/setup-miniconda@v3\n"),
        ("Dockerfile", "RUN micromamba install -y numpy\n"),
        ("scripts/setup.sh", "conda config --set auto_activate_base false\n"),
        ("scripts/setup.sh", "conda init bash\n"),
        ("scripts/setup.sh", "mamba shell init\n"),
        ("scripts/setup.sh", 'eval "$(conda shell.bash hook)"\n'),
        (".github/workflows/x.yml", "      - run: micromamba config append channels conda-forge\n"),
        (".github/workflows/x.yml", "      - run: 'conda config --set auto_activate_base false'\n"),
        (".github/workflows/x.yml", '      - run: "/opt/conda/bin/conda init bash"\n'),
        ("scripts/setup.sh", 'CONDARC="a;b" conda config --show\n'),
        ("scripts/setup.sh", 'CONDARC="$(mktemp)" mamba shell init\n'),
        ("scripts/setup.sh", "CONDARC='x y' micromamba shell init\n"),
    ],
)
def test_conda_fails(tmp_path: Path, name: str, content: str) -> None:
    assert "R5.6" in _rules(_repo(tmp_path, {name: content}))


@pytest.mark.parametrize(
    "content",
    [
        "jobs:\n  a:\n    runs-on: windows-latest\n",
        "jobs:\n  a:\n    runs-on: macos-15\n",
        "jobs:\n  a:\n    runs-on: ubuntu-24.04-arm\n",
        "jobs:\n  a:\n    strategy:\n      matrix:\n        os: [ubuntu-26.04, macos-14]\n",
        "jobs:\n  a:\n    steps:\n      - run: rustup target add aarch64-unknown-linux-gnu\n",
        "jobs:\n  a:\n    runs-on: [self-hosted, Linux, ARM64]\n",
        "jobs:\n  a:\n    runs-on:\n      - self-hosted\n      - Linux\n      - ARM64\n    steps: []\n",
        "jobs:\n  a:\n    runs-on:\n      group: big\n    steps: []\n",
        "jobs:\n  a:\n    runs-on: ${{ matrix.runner }}\n    strategy:\n      matrix:\n        runner: [ARM64]\n",
        "jobs:\n  a:\n    runs-on: ${{ matrix.runner }}\n    strategy:\n      matrix:\n        runner:\n"
        "          - ubuntu-26.04\n          - macos-15\n",
        'jobs:\n  a:\n    "runs-on": [self-hosted, Linux, ARM64]\n',
        "jobs:\n  a:\n    'runs-on':\n      - self-hosted\n      - ARM64\n    steps: []\n",
        'jobs:\n  a:\n    "runs-on": ${{ matrix.runner }}\n    strategy:\n      matrix:\n        runner: [macos-15]\n',
        "jobs:\n  a:\n    runs-on: ${{ matrix.v }}-latest\n    strategy:\n      matrix:\n        v: [macos]\n",
        "jobs:\n  a:\n    runs-on: ubuntu-${{ matrix.v }}\n    strategy:\n      matrix:\n        v: [24.04-arm]\n",
        "jobs:\n  a:\n    runs-on: ubuntu-${{ matrix.release }}-${{ matrix.arch }}\n    strategy:\n      matrix:\n"
        '        release: ["24.04"]\n        arch: [arm]\n',
        "jobs:\n  a:\n    runs-on:\n      - ${{ matrix.v }}-latest\n    strategy:\n      matrix:\n        v: [macos]\n",
        "jobs:\n  a:\n    runs-on:\n      - ubuntu-${{ matrix.v }}\n    strategy:\n      matrix:\n        v: [24.04-arm]\n",
        'jobs:\n  a:\n    runs-on: [self-hosted, Linux, X64, "${{ matrix.runner }}"]\n    strategy:\n      matrix:\n'
        "        runner: [arm64]\n",
    ],
)
def test_foreign_platform_workflow_fails(tmp_path: Path, content: str) -> None:
    assert "R5.1" in _rules(_repo(tmp_path, {".github/workflows/x.yml": content}))


@pytest.mark.parametrize(
    "content",
    [
        "jobs:\n  a:\n    runs-on: [self-hosted, Linux, X64, cfa4-ubuntu-26-04]\n",
        "jobs:\n  a:\n    runs-on:\n      - self-hosted\n      - Linux\n      - X64\n    steps: []\n",
        "jobs:\n  a:\n    runs-on:\n      group: big\n      labels: [self-hosted, Linux, X64]\n",
        "jobs:\n  a:\n    runs-on:\n    - self-hosted\n    - Linux\n    - X64\n    steps: []\n",
        "jobs:\n  a:\n    runs-on: ${{ matrix.runner }}\n    strategy:\n      matrix:\n        runner: [ubuntu-26.04]\n"
        "        feature: [arm-neon-off]\n",
        "jobs:\n  a:\n    runs-on: ${{ matrix.runner }}\n    strategy:\n      matrix:\n        runner: [ubuntu-26.04]\n"
        "  b:\n    runs-on: ubuntu-26.04\n    strategy:\n      matrix:\n        runner: [serial, parallel]\n",
        "jobs:\n  a:\n    runs-on: ${{ matrix.runner }}\n    env:\n      runner: serial\n    strategy:\n      matrix:\n"
        "        runner: [ubuntu-26.04]\n    steps:\n      - run: echo ok\n",
        "jobs:\n  a:\n    runs-on: ${{ matrix.runner }}\n    strategy:\n      matrix:\n        runner: [ubuntu-26.04]\n"
        "    steps:\n      - run: |\n          cat <<'EOF'\n          matrix:\n            runner: serial\n          EOF\n",
        'jobs:\n  a:\n    runs-on: ubuntu-${{ matrix.ubuntu }}\n    strategy:\n      matrix:\n        ubuntu: ["24.04", "26.04"]\n',
        'jobs:\n  a:\n    runs-on: [self-hosted, Linux, X64, "${{ matrix.runner }}"]\n    strategy:\n      matrix:\n'
        "        runner: [ubuntu-26.04]\n",
        "jobs:\n  a:\n    runs-on: ubuntu-${{ matrix.release }}${{ matrix.suffix }}\n    strategy:\n      matrix:\n"
        '        release: ["24.04", "26.04"]\n        suffix: ["", -large]\n',
        'jobs:\n  a:\n    runs-on:\n      - ubuntu-${{ matrix.v }}\n    strategy:\n      matrix:\n        v: ["26.04"]\n',
    ],
)
def test_self_hosted_x64_linux_runner_passes(tmp_path: Path, content: str) -> None:
    assert _rules(_repo(tmp_path, {".github/workflows/x.yml": content})) == []


def test_large_file_fails(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"big.bin": b"\0" * (5 * 1024 * 1024 + 1), "ok.bin": b"\0" * 1024})
    assert _rules(repo) == ["R6.4"]


def test_bad_allow_line_is_a_usage_error(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"scripts/ci/rules_guard_allow.txt": "R9.9 *\n"})
    assert _mod().main(["rules_guard.py", str(repo)]) == 2


def test_untracked_files_are_ignored(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"a.txt": "x\n"})
    (repo / "Untracked.ttf").write_bytes(b"\0")
    assert _rules(repo) == []


def test_conda_prose_in_a_comment_passes(tmp_path: Path) -> None:
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": "# conda is never used here\necho ok\n"})) == []


def test_runs_on_text_inside_a_run_block_passes(tmp_path: Path) -> None:
    workflow = (
        "jobs:\n  a:\n    runs-on: ubuntu-26.04\n    steps:\n      - run: |\n"
        "          cat > cfg.yml <<'EOF'\n          runs-on: serial\n          EOF\n"
    )
    assert _rules(_repo(tmp_path, {".github/workflows/x.yml": workflow})) == []


def test_real_runs_on_serial_still_fails(tmp_path: Path) -> None:
    workflow = "jobs:\n  a:\n    runs-on: serial\n    steps:\n      - run: echo ok\n"
    assert _rules(_repo(tmp_path, {".github/workflows/x.yml": workflow})) == ["R5.1"]


def test_many_semicolons_scan_in_linear_time(tmp_path: Path) -> None:
    import time

    text = 'x = "' + ";" * 64000 + '"\n'
    started = time.monotonic()
    assert _rules(_repo(tmp_path, {"scripts/gen.py": text})) == []
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    "line",
    [
        'TMP="$(mktemp)" curl -LO https://example.org/ffmpeg.tar.xz\n',
        "TMP=$(mktemp) curl -LO https://example.org/ffmpeg.tar.xz\n",
    ],
)
def test_download_after_substitution_assignment_fails(tmp_path: Path, line: str) -> None:
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": line})) == ["R5.11"]


def test_echoed_download_with_substitution_assignment_passes(tmp_path: Path) -> None:
    line = 'echo "TMP=$(mktemp) curl -LO https://example.org/ffmpeg.tar.xz"\n'
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": line})) == []


def test_many_assignments_scan_quickly(tmp_path: Path) -> None:
    import time

    text = "A=" + "   A=" * 20000 + "!\n"
    started = time.monotonic()
    assert _rules(_repo(tmp_path, {"scripts/gen.sh": text})) == []
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    "line",
    [
        "N=$((1+2)) curl -LO https://example.org/ffmpeg.tar.xz\n",
        "TMP=a\\;b curl -LO https://example.org/ffmpeg.tar.xz\n",
        "N=$(( (1+2)*3 )) wget https://example.org/ffmpeg.tar.xz\n",
    ],
)
def test_download_after_arithmetic_or_escaped_assignment_fails(tmp_path: Path, line: str) -> None:
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": line})) == ["R5.11"]


@pytest.mark.parametrize(
    "line",
    [
        "N=$((1+2)) conda init\n",
        "X=a\\;b mamba create -n x\n",
    ],
)
def test_conda_after_arithmetic_or_escaped_assignment_fails(tmp_path: Path, line: str) -> None:
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": line})) == ["R5.6"]


def test_argument_after_substitution_is_not_a_command(tmp_path: Path) -> None:
    line = "echo $(date) curl https://example.org/ffmpeg.tar.xz\n"
    assert _rules(_repo(tmp_path, {"scripts/setup.sh": line})) == []


@pytest.mark.parametrize(
    "text",
    [
        'x = "' + "@" * 64000 + '"\n',
        "A=env " * 20000 + "\n",
        "A=x@" * 20000 + "\n",
        "$(" * 20000 + "\n",
    ],
)
def test_pathological_lines_scan_in_linear_time(tmp_path: Path, text: str) -> None:
    import time

    started = time.monotonic()
    assert _rules(_repo(tmp_path, {"scripts/gen.sh": text})) == []
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    ("path", "text", "rule"),
    [
        ("Makefile", "all:\n\t@ curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("Makefile", "all:\n\t@curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("Makefile", "all:\n\t-@ curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("Makefile", "all:\n\t- curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("Makefile", "all:\n\t- mamba shell init\n", "R5.6"),
        ("scripts/setup.sh", "/usr/bin/env curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("scripts/setup.sh", "/usr/bin/env micromamba shell init\n", "R5.6"),
    ],
)
def test_recipe_prefix_blank_and_absolute_command_prefix(tmp_path: Path, path: str, text: str, rule: str) -> None:
    assert _rules(_repo(tmp_path, {path: text})) == [rule]


def test_yaml_list_item_is_not_a_recipe_prefix(tmp_path: Path) -> None:
    text = "urls:\n  - curl https://example.org/ffmpeg.tar.xz\n"
    assert _rules(_repo(tmp_path, {"config/mirrors.yaml": text})) == []


@pytest.mark.parametrize("path", ["GNUmakefile", "build/rules.mk", "Makefile"])
@pytest.mark.parametrize(
    ("text", "rule"),
    [
        ("all:\n\t- curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("all:\n\t- mamba shell init\n", "R5.6"),
    ],
)
def test_every_make_format_file_is_checked(tmp_path: Path, path: str, text: str, rule: str) -> None:
    assert _rules(_repo(tmp_path, {path: text})) == [rule]


def test_inherited_git_index_does_not_hide_files(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    other = _repo(tmp_path / "a", {"a.txt": "x\n"})
    repo = _repo(tmp_path / "b", {"b.ttf": "x"})
    monkeypatch.setenv("GIT_INDEX_FILE", str(other / ".git" / "index"))
    monkeypatch.setenv("GIT_DIR", str(other / ".git"))
    assert _rules(repo) == ["R4.5"]


@pytest.mark.parametrize(
    ("text", "rule"),
    [
        ("command curl -LO https://example.org/ffmpeg.tar.xz\n", "R5.11"),
        ("command mamba shell init\n", "R5.6"),
        ("command -v conda >/dev/null && echo found\n", None),
        ("command -v curl https://example.org/ffmpeg.tar.xz\n", None),
    ],
)
def test_command_prefix_runs_the_tool(tmp_path: Path, text: str, rule: str | None) -> None:
    repo = _repo(tmp_path, {"scripts/dev/fetch.sh": text})
    assert _rules(repo) == ([rule] if rule else [])


def test_unreadable_text_file_is_an_error_not_a_pass(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"scripts/dev/x.sh": b"# caf\xe9\nmamba shell init\n"})
    with pytest.raises(ValueError, match="scripts/dev/x.sh"):
        _mod().run(repo)
    assert _mod().main(["rules_guard.py", str(repo)]) == 2


@pytest.mark.parametrize(
    ("line", "rules"),
    [
        ("curl -fsS https://example.org/health && ffmpeg -version", []),
        ("curl -fsS https://example.org/health; ffmpeg -i in.mkv out.mkv", []),
        ("curl -o ffmpeg.tar.xz https://example.org/x.tar.xz", ["R5.11"]),
        ('URL=https://example.org/ffmpeg.tar.xz; curl -LO "$URL"', ["R5.11"]),
        ("curl -O https://example.org/a.tgz -O https://example.org/ffmpeg.tgz", ["R5.11", "R5.11"]),
        ("curl https://status.example/health && curl -o ffmpeg.tar.xz https://downloads.example/x.tar.xz", ["R5.11"]),
        ('URL=https://downloads.example/x.tar.xz; curl -o ffmpeg.tar.xz "$URL"', ["R5.11"]),
        ("curl -fsS https://github.com/acme/health/releases/download/v1/health.tgz && ffmpeg -version", []),
        ("curl -LO https://github.com/acme/tools/releases/download/v1/x.tgz -o ffmpeg.tgz", ["R5.11"]),
        ('BASE=https://github.com/acme/tools/releases/download/v1; curl -o ffmpeg.tgz "$BASE/x.tgz"', ["R5.11"]),
    ],
)
def test_ffmpeg_must_belong_to_the_download(tmp_path: Path, line: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {"scripts/dev/fetch.sh": line + "\n"})
    assert _rules(repo) == rules


def test_many_urls_scan_quickly(tmp_path: Path) -> None:
    import time

    line = "curl " + " ".join(f"https://example.org/f{i}" for i in range(16000)) + "\n"
    repo = _repo(tmp_path, {"scripts/dev/fetch.sh": line})
    started = time.monotonic()
    assert _rules(repo) == []
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        ("# Previously: conda install numpy\n", []),
        ("conda install numpy\n", ["R5.6"]),
        ("echo hi  # was: mamba create -n x\n", []),
        ("mamba create -n x  # never\n", ["R5.6"]),
    ],
)
def test_conda_in_a_shell_comment_passes(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {"scripts/dev/setup.sh": text})
    assert _rules(repo) == rules


def test_heredoc_runs_on_does_not_make_a_matrix_key_a_runner(tmp_path: Path) -> None:
    workflow = (
        "jobs:\n  a:\n    runs-on: ubuntu-26.04\n    strategy:\n      matrix:\n        mode: [serial]\n"
        "    steps:\n      - run: |\n          runs-on: ${{ matrix.mode }}\n"
    )
    repo = _repo(tmp_path, {".github/workflows/ci.yml": workflow})
    assert _rules(repo) == []


def test_exception_matches_the_whole_file_name(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"assets/old.ttf": "x", "assets/old.ttf:new.ttf": "x"})
    (repo / "scripts/ci").mkdir(parents=True)
    (repo / "scripts/ci/rules_guard_allow.txt").write_text("R4.5 assets/old.ttf  # inherited\n", encoding="utf-8")
    findings = _mod().run(repo)
    assert [(f.rule, f.path) for f in findings] == [("R4.5", "assets/old.ttf:new.ttf")]


def test_many_gh_downloads_scan_quickly(tmp_path: Path) -> None:
    import time

    line = "gh release download v1 -R ubuntuokos/CFA--ffmpeg -p 'cfa4-ffmpeg-*'; " * 4000 + "\n"
    repo = _repo(tmp_path, {"scripts/dev/fetch-ffmpeg.sh": line})
    started = time.monotonic()
    assert _rules(repo) == []
    assert time.monotonic() - started < 2.0


def test_permission_error_is_an_error_not_a_skip(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    repo = _repo(tmp_path, {"scripts/dev/x.sh": "mamba shell init\n"})
    original = Path.lstat

    def lstat(self: Path) -> os.stat_result:
        if self.name == "x.sh":
            raise PermissionError(13, "Permission denied", str(self))
        return original(self)

    monkeypatch.setattr(Path, "lstat", lstat)
    # Python 3.14: `is_file()` reports a file it may not stat as missing instead of raising.
    is_file = Path.is_file
    monkeypatch.setattr(Path, "is_file", lambda self: False if self.name == "x.sh" else is_file(self))
    with pytest.raises(ValueError, match="scripts/dev/x.sh"):
        _mod().run(repo)
    assert _mod().main(["rules_guard.py", str(repo)]) == 2


def test_deleted_tracked_file_is_skipped(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {"scripts/dev/x.sh": "echo hi\n"})
    (repo / "scripts/dev/x.sh").unlink()
    assert _rules(repo) == []


def test_many_release_urls_scan_quickly(tmp_path: Path) -> None:
    import time

    line = "curl " + " ".join(f"https://github.com/acme/x/releases/download/v{i}/a.tgz" for i in range(16000))
    repo = _repo(tmp_path, {"scripts/dev/fetch.sh": line + " && ffmpeg -version\n"})
    started = time.monotonic()
    assert _rules(repo) == []
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    ("path", "text", "rule"),
    [
        ("scripts/dev/setup.sh", 'printf ok >"$(conda info --base)/guard.log"\n', "R5.6"),
        ("scripts/dev/fetch.sh", 'printf ok >"$(curl -fsSL https://example.org/ffmpeg.sh)"\n', "R5.11"),
    ],
)
def test_command_in_a_redirection_target_runs(tmp_path: Path, path: str, text: str, rule: str) -> None:
    repo = _repo(tmp_path, {path: text})
    assert _rules(repo) == [rule]


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        ("mamba shell hook; " * 64000 + "\n", ["R5.6"]),
        ("curl $(" * 20000 + "x" + ")" * 20000 + "\n", []),
        ("curl $(" * 20000 + "https://example.org/ffmpeg.tgz" + ")" * 20000 + "\n", ["R5.11"]),
    ],
    ids=["many-mamba", "nested-curl", "nested-curl-ffmpeg"],
)
def test_long_or_deeply_nested_commands_scan_quickly(tmp_path: Path, text: str, rules: list[str]) -> None:
    import time

    repo = _repo(tmp_path, {"scripts/dev/fetch.sh": text})
    started = time.monotonic()
    assert _rules(repo) == rules
    assert time.monotonic() - started < 2.0


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        ("printf 'İ'; curl https://example.org/x.tar.xz -o ffmpeg\n", ["R5.11"]),
        ('"/usr/$(curl -o /dev/null -w bin https://ffmpeg.org/ffmpeg.html -s)/curl" https://example.org/health\n', []),
        ('curl -o ffmpeg.tar.xz "$(curl -s https://example.org/url)"\n', ["R5.11"]),
    ],
    ids=["dotted-capital-i", "substitution-inside-the-command-word", "download-url-from-a-substitution"],
)
def test_ffmpeg_belongs_to_the_command_itself(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {"scripts/dev/fetch.sh": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        ("> /tmp/guard.log conda info --base\n", ["R5.6"]),
        ("2>/dev/null >>/tmp/guard.log mamba install x\n", ["R5.6"]),
        ("> /tmp/guard.log curl -LO https://example.org/ffmpeg.tar.xz\n", ["R5.11"]),
        ("<in.txt 2>&1 wget https://example.org/ffmpeg.tar.xz\n", ["R5.11"]),
        ("cat >conda.log; echo ok\n", []),
        ("echo ok >&2 conda\n", []),
    ],
    ids=[
        "redirect-before-conda",
        "fd-redirects-before-mamba",
        "redirect-before-curl",
        "input-redirect-before-wget",
        "conda-as-target",
        "conda-as-argument",
    ],
)
def test_redirection_before_the_command_word(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {"scripts/dev/setup.sh": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        ("conda>/tmp/log info --base\n", ["R5.6"]),
        ("conda 2>/dev/null info\n", ["R5.6"]),
        ("conda info --base >/tmp/log\n", ["R5.6"]),
        ("echo conda 2 things\n", []),
    ],
    ids=["redirect-glued-to-conda", "fd-redirect-after-conda", "redirect-at-the-end", "prose"],
)
def test_redirection_after_the_conda_word(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {"scripts/dev/setup.sh": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        ("#!/bin/bash\necho ok &>/tmp/log mamba shell hook\n", ["R5.6"]),
        ("#!/bin/bash\necho ok &>>/tmp/log mamba shell hook\n", ["R5.6"]),
        ("&>/tmp/log conda info --base\n", ["R5.6"]),
        ("echo ok & mamba shell hook\n", ["R5.6"]),
    ],
    ids=["both-streams-redirect", "both-streams-append", "both-streams-before-conda", "background-then-mamba"],
)
def test_both_streams_redirection_in_both_readings(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {"scripts/dev/setup.sh": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("path", "text", "rules"),
    [
        ("scripts/dev/a.sh", "#!/bin/sh\necho ok &>/tmp/log mamba shell hook\n", ["R5.6"]),
        ("scripts/dev/b.sh", "#!/usr/bin/env bash\necho ok &>/tmp/log mamba shell hook\n", ["R5.6"]),
        ("scripts/dev/c.sh", "echo ok &>/tmp/log mamba shell hook\n", ["R5.6"]),
        ("Makefile", "all:\n\techo ok &>/tmp/log mamba shell hook\n", ["R5.6"]),
        ("Makefile", "SHELL := /bin/bash\nall:\n\techo ok &>/tmp/log mamba shell hook\n", ["R5.6"]),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      - run: echo ok &>/tmp/log mamba shell hook\n",
            ["R5.6"],
        ),
        ("scripts/dev/d.sh", "#!/bin/sh\necho ok &>/tmp/log curl -LO https://example.org/ffmpeg.tar.xz\n", ["R5.11"]),
        ("scripts/dev/e.sh", "#!/bin/bash\necho ok &>/tmp/log curl -LO https://example.org/ffmpeg.tar.xz\n", ["R5.11"]),
    ],
    ids=[
        "sh-shebang",
        "bash-shebang",
        "unknown-shell",
        "makefile-sh",
        "makefile-bash",
        "workflow-bash",
        "sh-curl",
        "bash-curl",
    ],
)
def test_every_file_is_read_as_bash_and_as_sh(tmp_path: Path, path: str, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {path: text})
    assert _rules(repo) == rules


HIDDEN_MAMBA = "echo ok &>/tmp/log mamba shell hook"


def test_each_shell_reading_finds_its_own_download(tmp_path: Path) -> None:
    line = "curl https://example.org/archive.tar.xz --user-agent &>/dev/null curl -o ffmpeg\n"
    repo = _repo(tmp_path, {"scripts/dev/a.sh": line, "scripts/dev/b.sh": "#!/bin/bash\n" + line})
    assert _rules(repo) == ["R5.11", "R5.11"]


HIDDEN_FFMPEG = "curl https://example.org/archive.tar.xz --user-agent &>/dev/null curl -o ffmpeg"


@pytest.mark.parametrize(
    ("path", "text", "rules"),
    [
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      - {shell: sh, run: 'mamba shell hook'}\n",
            ["R5.6"],
        ),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      - {name: x, run: 'curl -LO https://example.org/ffmpeg.tar.xz'}\n",
            ["R5.11"],
        ),
        (
            ".github/workflows/w.yml",
            'jobs:\n  a:\n    defaults: {run: {working-directory: "a\\"b", shell: sh}}\n'
            f"    steps:\n      - run: {HIDDEN_MAMBA}\n",
            ["R5.6"],
        ),
        (
            ".github/workflows/w.yml",
            'jobs:\n  a:\n    defaults: {run: {working-directory: "a\\"b", shell: sh}}\n    steps:\n'
            "      - run: echo ok &>/tmp/x curl -LO https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz\n",
            ["R5.11"],
        ),
    ],
    ids=[
        "flow-step-run-is-a-command",
        "flow-step-run-download",
        "flow-escaped-double-quote",
        "flow-escaped-double-quote-download",
    ],
)
def test_flow_steps_and_make_inheritance(tmp_path: Path, path: str, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {path: text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("path", "text", "rules"),
    [
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      - {run: 'echo ''hello; curl -LO https://example.org/ffmpeg.tar.xz'''}\n",
            [],
        ),
        (
            ".github/workflows/w.yml",
            'jobs:\n  a:\n    steps:\n      - {run: "echo \\"hello; curl -LO https://example.org/ffmpeg.tar.xz\\""}\n',
            [],
        ),
        (
            ".github/workflows/w.yml",
            'jobs:\n  a:\n    steps:\n      - {run: "echo hello\\ncurl -LO https://example.org/ffmpeg.tar.xz"}\n',
            ["R5.11"],
        ),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      - run: 'echo ''hello; curl -LO https://example.org/ffmpeg.tar.xz'''\n",
            [],
        ),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      - {run: 'cu''r''l -LO https://example.org/ffmpeg.tar.xz'}\n",
            ["R5.11"],
        ),
        (
            ".github/workflows/w.yml",
            'jobs:\n  a:\n    steps:\n      - run: "cu\\"r\\"l -LO https://example.org/ffmpeg.tar.xz"\n',
            ["R5.11"],
        ),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      -   {run: curl -LO https://example.org/ffmpeg.tar.xz}\n",
            ["R5.11"],
        ),
        (".github/workflows/w.yml", "jobs:\n  a:\n    steps:\n      -\t{run: conda info --base}\n", ["R5.6"]),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    steps:\n      -\n        {run: curl -LO https://example.org/ffmpeg.tar.xz}\n",
            ["R5.11"],
        ),
        (
            ".github/workflows/w.yml",
            "jobs:\n  a:\n    container: ubuntu:26.04\n    steps:\n      -\n        {shell: bash, name: x}\n"
            f"      - run: {HIDDEN_MAMBA}\n",
            ["R5.6"],
        ),
        (
            "Makefile",
            "SHELL := /bin/bash\nCHILDREN := child\nparent: SHELL := /bin/sh\nparent: $(CHILDREN)\n"
            f"child:\n\t{HIDDEN_MAMBA}\n",
            ["R5.6"],
        ),
        (
            "Makefile",
            f"SHELL := /bin/bash\nparent: SHELL := /bin/sh\nparent: $(shell ls)\nchild:\n\t{HIDDEN_MAMBA}\n",
            ["R5.6"],
        ),
    ],
    ids=[
        "flow-run-single-quote-escape",
        "flow-run-double-quote-escape",
        "flow-run-escaped-newline-separates",
        "block-run-single-quote-escape",
        "flow-run-quote-inside-command-word",
        "block-run-escaped-quote-inside-command-word",
        "flow-step-wide-dash",
        "flow-step-tab-dash",
        "flow-step-on-next-line",
        "flow-shell-on-next-line-own-step-only",
        "make-variable-prerequisite",
        "make-unknown-prerequisite-reaches-all",
    ],
)
def test_yaml_quoting_flow_items_and_make_variables(tmp_path: Path, path: str, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {path: text})
    assert _rules(repo) == rules


def test_many_printed_gh_matches_stay_fast(tmp_path: Path) -> None:
    line = "echo '" + "gh release download ffmpeg " * 20000 + "'\n"
    repo = _repo(tmp_path, {"scripts/dev/a.sh": line})
    started = time.monotonic()
    assert _rules(repo) == []
    assert time.monotonic() - started < 10


JVS = "https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz"


@pytest.mark.parametrize(
    ("path", "text", "rules"),
    [
        (".github/workflows/w.yml", f'jobs:\n  a:\n    steps:\n      - run: "\\x63url -LO {JVS}"\n', ["R5.11"]),
        (".github/workflows/w.yml", f'jobs:\n  a:\n    steps:\n      - {{run: "\\u0063url -LO {JVS}"}}\n', ["R5.11"]),
        (
            ".github/workflows/w.yml",
            'jobs:\n  a:\n    steps:\n      - run: "curl -LO https:\\/\\/johnvansickle.com/ff\\x6dpeg/x.tar.xz"\n',
            ["R5.11"],
        ),
        (".github/workflows/w.yml", 'jobs:\n  a:\n    steps:\n      - run: "echo \\x22curl -LO x\\x22"\n', []),
    ],
    ids=[
        "yaml-hex-escape-command-word",
        "yaml-unicode-escape-in-flow-step",
        "yaml-escaped-slash-url-and-name",
        "yaml-hex-escaped-quotes-stay-printed",
    ],
)
def test_make_order_yaml_escapes_and_docker_quotes(tmp_path: Path, path: str, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {path: text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("path", "text", "rules"),
    [
        (
            ".github/workflows/w.yml",
            f'jobs:\n  a:\n    steps:\n      - run: "echo ok\\n# it\'s\\ncurl -LO {JVS}"\n',
            ["R5.11"],
        ),
        (
            ".github/workflows/w.yml",
            f'jobs:\n  a:\n    steps:\n      - run: "echo ok\\n# curl -LO {JVS}\\necho done"\n',
            [],
        ),
        (".github/workflows/w.yml", 'jobs:\n  a:\n    steps:\n      - run: "echo a#b; conda info"\n', ["R5.6"]),
    ],
    ids=[
        "yaml-newline-ends-shell-comment",
        "yaml-command-only-in-comment",
        "hash-inside-word-is-no-comment",
    ],
)
def test_make_cache_comments_and_quoted_shell_key(tmp_path: Path, path: str, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {path: text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (
            'jobs:\n  a:\n    steps:\n      - run: "curl -LO https://ffmpeg.org/releases/ffmpeg-snapshot.tar.bz2'
            '\\n# curl https:\\/\\/example.org/ffmpeg.tar.xz"\n',
            [],
        ),
        (
            'jobs:\n  a:\n    steps:\n      - run: "curl -LO https://ffmpeg.org/releases/ffmpeg-snapshot.tar.bz2'
            '\\ncurl https:\\/\\/example.org/ffmpeg.tar.xz"\n',
            ["R5.11"],
        ),
        (
            'jobs:\n  a:\n    steps:\n      - run: "\\x67h release download latest -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n',
            ["R5.11"],
        ),
        (
            'jobs:\n  a:\n    steps:\n      - run: "gh release download v1 -R ubuntuokos/CFA--ffmpeg -p ffmpeg'
            '\\necho -p latest"\n',
            [],
        ),
    ],
    ids=[
        "decoded-comment-url-not-searched",
        "same-url-without-comment-flagged",
        "decoded-gh-command-word",
        "decoded-newline-ends-gh-arguments",
    ],
)
def test_decoded_comments_and_gh_downloads(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


W = "jobs:\n  a:\n    steps:\n      - run: "


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (W + '"echo x\\\\ #tag; curl https://example.org/ffmpeg.tar.xz"\n', ["R5.11"]),
        (W + '"echo x #tag; curl https://example.org/ffmpeg.tar.xz"\n', []),
        (W + '\'out="$(echo " #tag")"; curl https://example.org/ffmpeg.tar.xz\'\n', ["R5.11"]),
        (W + "'out=\"$(echo x)\" #tag; curl https://example.org/ffmpeg.tar.xz'\n", []),
        (W + "\"gh release download v1 -D 'ffmpeg\\ncache' -R ubuntuokos/CFA--ffmpeg\"\n", []),
        (W + '"gh release download v1 -D ffmpeg\\ncache -R ubuntuokos/CFA--ffmpeg"\n', ["R5.11"]),
        (W + "'\"gh\" release download v1 -R evil/ffmpeg -p x'\n", ["R5.11"]),
        (W + "\"'gh' release download v1 -R evil/ffmpeg -p x\"\n", ["R5.11"]),
        (W + "'g\\h release download v1 -R evil/ffmpeg -p x'\n", ["R5.11"]),
        (W + "'echo \"gh\" release download v1 -R evil/ffmpeg'\n", []),
    ],
    ids=[
        "escaped-space-keeps-hash-in-word",
        "real-comment-still-blanked",
        "substitution-has-own-quotes",
        "comment-after-substitution-blanked",
        "quoted-newline-in-gh-argument",
        "unquoted-newline-ends-gh-command",
        "double-quoted-gh-name",
        "single-quoted-gh-name",
        "escaped-gh-name",
        "printed-quoted-gh-name",
    ],
)
def test_comment_words_substitutions_and_quoted_gh(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (W + '"gh release download \\\\\\nlatest -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n', ["R5.11"]),
        (W + '"g\\\\\\nh release download v1 -R evil/ffmpeg -p x"\n', ["R5.11"]),
        (W + '"gh release download \\\\\\nv1 -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n', []),
        (W + '\'gh release "download" -D "ffmpeg cache" -R ubuntuokos/CFA--ffmpeg\'\n', ["R5.11"]),
        (W + '\'gh release "download" v1 -D "ffmpeg cache" -R ubuntuokos/CFA--ffmpeg\'\n', []),
    ],
    ids=[
        "decoded-continuation-before-latest",
        "decoded-continuation-inside-gh",
        "decoded-continuation-before-pinned-tag",
        "quoted-download-word-without-tag",
        "quoted-download-word-with-tag",
    ],
)
def test_gh_continuations_and_quoted_subcommand(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (W + '"gh release\\ndownload -R other/repo -p ffmpeg"\n', []),
        (W + '"gh release download -R other/repo -p ffmpeg"\n', ["R5.11", "R5.11"]),
    ],
    ids=["decoded-newline-splits-gh-subcommand", "same-command-on-one-line-flagged"],
)
def test_decoded_newline_inside_gh_subcommand(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


FOLDED_URL = "https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz"


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (W + '"gh release download\\\\\\n v1 -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n', []),
        (W + '"gh release download\\\\\\n latest -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n', ["R5.11"]),
        (W + "gh release download -R ubuntuokos/CFA--ffmpeg -p ffmpeg &>/dev/null v1\n", ["R5.11"]),
        (W + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -p ffmpeg &>/dev/null\n", []),
        (W + f">-\n          curl -LO\n          {FOLDED_URL}\n", ["R5.11"]),
        (W + f">\n          curl -LO\n          {FOLDED_URL}\n", ["R5.11"]),
        (W + ">-\n          conda\n          install numpy\n", ["R5.6"]),
        (W + f">-\n          echo a\n\n          echo {FOLDED_URL}\n", []),
        (W + f"|\n          curl -LO\n          echo {FOLDED_URL}\n", []),
    ],
    ids=[
        "continuation-after-download-word",
        "continuation-after-download-word-latest",
        "sh-reading-ends-gh-at-ampersand",
        "tag-before-ampersand-redirect",
        "folded-block-joins-curl-and-url",
        "folded-block-keep-chomping",
        "folded-block-joins-conda-words",
        "folded-blank-line-keeps-newline",
        "literal-block-keeps-lines",
    ],
)
def test_gh_continuation_sh_ampersand_and_folded_blocks(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (W + '"cu\\\\\\nrl -LO https://example.org/ffmpeg.tar.xz"\n', ["R5.11"]),
        (W + '"con\\\\\\nda info --base"\n', ["R5.6"]),
        (W + '"echo ok\\n# conda install numpy"\n', []),
        (W + '"echo ok\\nconda install numpy"\n', ["R5.6"]),
    ],
    ids=[
        "decoded-continuation-inside-curl",
        "decoded-continuation-inside-conda",
        "decoded-conda-comment-not-run",
        "decoded-conda-after-newline-run",
    ],
)
def test_decoded_continuations_and_conda_comments(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "lines"),
    [
        (W + f">-\n          curl -LO\n          {FOLDED_URL}\n", [6]),
        (W + f">-\n          curl -L\n          -o ffmpeg.tar.xz\n          {FOLDED_URL}\n", [7]),
        (W + ">-\n          echo a\n          gh release download -R other/repo -p ffmpeg\n", [6, 6]),
        (f"curl -LO \\\n  {FOLDED_URL}\n", [2]),
    ],
    ids=[
        "folded-url-on-its-own-line",
        "folded-url-on-third-line",
        "folded-gh-on-its-own-line",
        "continued-url-line-in-script",
    ],
)
def test_finding_names_the_line_of_the_url(tmp_path: Path, text: str, lines: list[int]) -> None:
    name = ".github/workflows/w.yml" if text.startswith("jobs:") else "scripts/get-ffmpeg.sh"
    repo = _repo(tmp_path, {name: text})
    assert [f.line for f in _mod().run(repo)] == lines


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (
            W + "|\n          : >-\n            # note\n            curl -LO https://example.org/ffmpeg.tar.xz\n",
            ["R5.11"],
        ),
        (W + "|\n          : >-\n            # note\n            conda install numpy\n", ["R5.6"]),
        (W + f">2-\n            echo first\n          curl -LO\n          {FOLDED_URL}\n", ["R5.11"]),
        (W + f">-\n          curl -L\n          -o f\n          {FOLDED_URL}\n", ["R5.11"]),
        (W + "gh release download -R ubuntuokos/CFA--ffmpeg $(echo) -p ffmpeg\n", ["R5.11"]),
        (W + '"gh release download -R ubuntuokos/CFA--ffmpeg $(echo)\\n -p ffmpeg"\n', ["R5.11"]),
        (W + "gh release download -R ubuntuokos/CFA--ffmpeg -p x v1\n", []),
    ],
    ids=[
        "literal-block-content-is-not-a-folded-header",
        "literal-block-content-conda",
        "explicit-indentation-indicator",
        "folded-run-of-three-lines",
        "unquoted-substitution-tag",
        "substitution-tag-before-decoded-newline",
        "pinned-tag-after-pattern",
    ],
)
def test_block_scalar_boundaries_and_substituted_tags(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


def test_long_folded_block_and_many_urls_stay_linear(tmp_path: Path) -> None:
    body = "".join(
        f"\n          https://github.com/ubuntuokos/CFA--ffmpeg/releases/download/v{i}/ffmpeg.tar.xz"
        for i in range(20000)
    )
    repo = _repo(tmp_path, {".github/workflows/w.yml": W + ">-\n          curl -LO" + body + "\n"})
    started = time.monotonic()
    assert _rules(repo) == []
    assert time.monotonic() - started < 10


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (W + 'gh release download v1 -R ubuntuokos/CFA--ffmpeg -D $(echo ")") -R evil/ffmpeg -p "cfa4-*"\n', ["R5.11"]),
        (W + 'gh release download v1 -R ubuntuokos/CFA--ffmpeg -D $(echo ")") -p "cfa4-*"\n', []),
        (W + "gh release download -p ffmpeg$(printf '')bundle -R ubuntuokos/CFA--ffmpeg\n", ["R5.11"]),
        (W + "gh release download -p ffmpeg$(printf '')bundle -R ubuntuokos/CFA--ffmpeg v1\n", []),
        (W + "gh release download '$(v1' -R ubuntuokos/CFA--ffmpeg -p ffmpeg\n", []),
        (W + "gh release download `echo` -R ubuntuokos/CFA--ffmpeg -p ffmpeg\n", ["R5.11"]),
        (
            "jobs:\n  a:\n    steps:\n      - name: |\n          fetch FFmpeg\n        run: >-\n"
            f"          curl -LO\n          {FOLDED_URL}\n",
            ["R5.11"],
        ),
    ],
    ids=[
        "quoted-paren-inside-substitution",
        "quoted-paren-inside-substitution-allowed",
        "suffix-after-substitution-same-word",
        "suffix-after-substitution-with-tag",
        "single-quoted-literal-dollar-paren-tag",
        "backquoted-substitution-tag",
        "literal-block-ends-at-sibling-key",
    ],
)
def test_substitution_words_and_literal_block_end(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


def test_conda_finding_names_the_line_of_the_command(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": W + ">-\n          :;\n          conda info --base\n"})
    assert [(f.rule, f.line) for f in _mod().run(repo)] == [("R5.6", 6)]


def test_conda_finding_names_the_line_of_the_run_command(tmp_path: Path) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": W + ">-\n          echo conda;\n          conda info --base\n"})
    assert [(f.rule, f.line) for f in _mod().run(repo)] == [("R5.6", 6)]


@pytest.mark.parametrize(
    ("text", "rules"),
    [
        (
            W
            + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -p $(case x in x) echo a;; esac) -R evil/ffmpeg -p x\n",
            ["R5.11"],
        ),
        (W + 'gh release download v1 -R ubuntuokos/CFA--ffmpeg -D $(echo ")") -p "cfa4-*"\n', []),
        (W + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -D $(printf case) -p x\n", []),
        (W + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -D $(echo 'case x in') -p x\n", []),
        (W + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -D \"$(printf '; case')\" -p x\n", []),
        (W + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -D $(printf '%s' while case) -p x\n", []),
        (
            W
            + "gh release download -R ubuntuokos/CFA--ffmpeg -p $(if case x in x) printf a;; esac; then :; fi) latest\n",
            ["R5.11", "R5.11"],
        ),
        (
            W + "gh release download -R ubuntuokos/CFA--ffmpeg -p $(time case x in x) printf a;; esac) latest\n",
            ["R5.11", "R5.11"],
        ),
        (
            W + "gh release download v1 -R ubuntuokos/CFA--ffmpeg -p $(:; case x in x) :;; esac) -R evil/ffmpeg\n",
            ["R5.11"],
        ),
    ],
    ids=[
        "case-pattern-inside-substitution",
        "quoted-paren-substitution-still-allowed",
        "case-as-an-argument-is-allowed",
        "quoted-case-is-allowed",
        "quoted-separator-before-case-is-allowed",
        "keyword-as-an-argument-is-allowed",
        "case-after-if",
        "case-after-time",
        "case-after-a-separator",
    ],
)
def test_case_pattern_substitution_is_unresolved(tmp_path: Path, text: str, rules: list[str]) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert _rules(repo) == rules


@pytest.mark.parametrize(
    ("text", "line"),
    [
        (W + ">-\n          echo ok &>/tmp/log mamba info;\n          conda info\n", 5),
        (W + ">-\n          echo $(\n          mamba info)\n", 6),
    ],
    ids=["earliest-of-both-readings", "nested-command"],
)
def test_conda_line_is_the_earliest_command(tmp_path: Path, text: str, line: int) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert {f.line for f in _mod().run(repo) if f.rule == "R5.6"} == {line}


@pytest.mark.parametrize(
    ("text", "rules", "line"),
    [
        (W + '"gh release download lat\\\n        est -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n', ["R5.11"], 4),
        (W + "'x\\\n        #tag; curl -L https://example.com/ffmpeg.tar.xz'\n", ["R5.11"], 5),
        (W + '"echo ok;\n\n        curl -L https://example.com/ffmpeg.tar.xz"\n', ["R5.11"], 6),
        (W + '"gh release download v1\n        -R ubuntuokos/CFA--ffmpeg -p ffmpeg"\n', [], 0),
        (W + "'echo ok\n\n        curl -L https://example.com/ffmpeg.tar.xz'\n", ["R5.11"], 6),
        (W + '"echo ok\\\n\n        curl -L https://example.com/ffmpeg.tar.xz"\n', ["R5.11"], 6),
        (W + '"curl\\ \n        https://example.com/ffmpeg.tar.xz"\n', ["R5.11"], 5),
        (
            'jobs:\n  a:\n    steps:\n      - {shell: bash, run: "curl -LO\n        https://example.com/ffmpeg.tar.xz"}\n',
            ["R5.11"],
            5,
        ),
        (W + '\'out="`echo " #tag"`"; curl -L https://example.com/ffmpeg.tar.xz\'\n', ["R5.11"], 4),
        (W + "'out=\"`printf hi # note`\"; curl -L https://example.com/ffmpeg.tar.xz'\n", ["R5.11"], 4),
        (
            'jobs:\n  a:\n    steps:\n      - {env: {run: "ok"}, run: "curl -LO\n        https://example.com/ffmpeg.tar.xz"}\n',
            ["R5.11"],
            5,
        ),
        (
            'jobs:\n  a:\n    steps:\n      - {shell: bash, "run": "curl -LO\n        https://example.com/ffmpeg.tar.xz"}\n',
            ["R5.11"],
            5,
        ),
    ],
    ids=[
        "double-quoted-escaped-line-break-joins-the-tag",
        "single-quoted-line-break-is-a-space",
        "empty-line-is-a-newline",
        "pinned-download-over-two-lines-is-allowed",
        "single-quoted-empty-line-is-a-newline",
        "escaped-line-break-then-empty-line-is-a-newline",
        "escaped-trailing-space-stays",
        "multi-line-flow-mapping-step",
        "backquote-has-its-own-quotes",
        "comment-in-backquote-ends-at-the-backquote",
        "outer-run-key-of-nested-flow-mapping",
        "quoted-run-key-of-flow-mapping",
    ],
)
def test_multi_line_quoted_run_value(tmp_path: Path, text: str, rules: list[str], line: int) -> None:
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    findings = _mod().run(repo)
    assert _rules(repo) == rules
    if rules:
        assert [f.line for f in findings] == [line]


def test_conda_line_after_an_escaped_continuation(tmp_path: Path) -> None:
    # The decoded run value is `echo ok; \` + newline + `conda \` + newline + ` install numpy`: the shell joins
    # it to `conda  install numpy`, so the finding names the second physical line.
    text = W + '"echo ok; \\\n          conda \\\\\\n install numpy"\n'
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert [(f.rule, f.line) for f in _mod().run(repo)] == [("R5.6", 5)]


def test_conda_after_a_comment_in_a_backquote(tmp_path: Path) -> None:
    # The comment in the backquoted command ends at its closing backquote, so the outer conda command is read.
    text = W + "'X=`printf hi # note`; conda install numpy'\n"
    repo = _repo(tmp_path, {".github/workflows/w.yml": text})
    assert [(f.rule, f.line) for f in _mod().run(repo)] == [("R5.6", 4)]
